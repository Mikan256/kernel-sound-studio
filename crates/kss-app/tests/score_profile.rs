//! Score プロファイル統合テスト: 実コンテナ登録・プロファイル分離・
//! 編集→再生→MusicXML 往復をシェル経由で検証する。

use kss_app::ShellState;
use kss_container_api::{AUDIO_EDITOR, DAW_EDITOR, ProfileId, SCORE_EDITOR};
use kss_container_score::ScoreEditorState;
use kss_core::{PPQ, SamplePos};
use kss_score_model::{NoteType, Step};

#[test]
fn score_profile_uses_real_container_and_hides_daw_panels() {
    let state = ShellState::new(ProfileId::Score).unwrap();
    assert_eq!(state.profile(), Some(ProfileId::Score));
    assert!(state.host().is_initialized(SCORE_EDITOR));
    assert!(state.score_state().is_some());
    assert_eq!(state.initialized_ids(), vec![SCORE_EDITOR]);
    assert!(!state.host().is_initialized(AUDIO_EDITOR));
    assert!(!state.host().is_initialized(DAW_EDITOR));
    assert!(state.audio_state().is_none());
    assert!(state.daw_state().is_none());
    assert!(state.loaded_assets().contains(&"bravura-font"));
    assert!(state.loaded_assets().contains(&"score-layout"));

    let panels = state.host().panels_for_active_profile();
    assert!(!panels.is_empty());
    assert!(panels.iter().all(|(id, p)| {
        *id == SCORE_EDITOR && !p.panel_id.starts_with("audio-") && !p.panel_id.starts_with("daw-")
    }));
    assert!(panels.iter().any(|(_, p)| p.panel_id == "score-view"));
    let commands = state.host().commands_for_active_profile();
    assert!(commands.iter().any(|(_, c)| c.id == "score.add_note"));
    assert!(
        commands
            .iter()
            .all(|(_, c)| !c.id.starts_with("audio.") && !c.id.starts_with("daw."))
    );
    assert_eq!(state.shortcut_for("score.undo"), Some("ctrl+z"));
}

#[test]
fn daw_profile_does_not_load_or_initialize_score_container() {
    let state = ShellState::new(ProfileId::Daw).unwrap();
    assert!(state.host().is_initialized(AUDIO_EDITOR));
    assert!(state.host().is_initialized(DAW_EDITOR));
    assert!(!state.host().is_initialized(SCORE_EDITOR));
    assert!(state.score_state().is_none());
    assert!(!state.loaded_assets().contains(&"bravura-font"));
    assert!(!state.loaded_assets().contains(&"score-layout"));
    let panels = state.host().panels_for_active_profile();
    assert!(panels.iter().all(|(_, p)| p.panel_id != "score-view"));
}

#[test]
fn score_commands_and_shell_playback_cursor_sync() {
    let mut state = ShellState::new(ProfileId::Score).unwrap();
    state.execute_command("score.new").unwrap();
    state.execute_command("score.add_note").unwrap();
    assert_eq!(state.score_state().unwrap().score().note_count(), 1);
    state.execute_command("score.add_note").unwrap();
    assert_eq!(state.score_state().unwrap().score().note_count(), 2);
    state.execute_command("score.delete_note").unwrap();
    assert_eq!(state.score_state().unwrap().score().note_count(), 1);
    state.execute_command("score.undo").unwrap();
    assert_eq!(state.score_state().unwrap().score().note_count(), 2);
    state.execute_command("score.redo").unwrap();
    assert_eq!(state.score_state().unwrap().score().note_count(), 1);
    state.execute_command("score.toggle_rest").unwrap();
    assert!(state.score_state().unwrap().input_is_rest());
    state.execute_command("score.toggle_rest").unwrap();
    assert!(!state.score_state().unwrap().input_is_rest());
    assert!(state.execute_command("nope").is_err());

    // シェル再生コマンド → tick_preview → 共有トランスポートと譜面カーソルが一致。
    state.execute_command("transport.play").unwrap();
    let c0 = state.score_state().unwrap().playback_cursor();
    state.tick_preview(2_400).unwrap();
    let pos = state.host().transport().position;
    assert_eq!(pos, SamplePos(2_400));
    let c1 = state.score_state().unwrap().playback_cursor();
    assert!(c1.tick > c0.tick || c1.x >= c0.x);
    state.execute_command("transport.stop").unwrap();
    assert!(!state.host().transport().playing);
}

#[test]
fn score_e2e_edit_undo_play_and_musicxml_roundtrip_via_shell() {
    let mut state = ShellState::new(ProfileId::Score).unwrap();
    state.execute_command("score.new").unwrap();
    let (first_note, xml, imported_notes) = {
        let score = state.score_state_mut().unwrap();
        score.set_input_duration(NoteType::Quarter, 0);
        let n1 = score.insert_pitch(Step::C, 4, None).unwrap();
        score.insert_pitch(Step::D, 4, None).unwrap();
        score.insert_pitch(Step::E, 4, None).unwrap();
        score.insert_pitch(Step::F, 4, None).unwrap();
        score.select_note(n1).unwrap();
        score.set_selected_pitch(Step::G, 4, None).unwrap();
        assert_eq!(score.score().note(n1).unwrap().midi_pitch(), Some(67));
        score.undo().unwrap();
        assert_eq!(score.score().note(n1).unwrap().midi_pitch(), Some(60));
        score.redo().unwrap();
        assert_eq!(score.score().note(n1).unwrap().midi_pitch(), Some(67));

        score.set_playback_sample(SamplePos(24_000));
        let cursor = score.playback_cursor();
        assert_eq!(cursor.tick, PPQ);
        assert!(cursor.x > 0.0);

        let xml = score.export_musicxml();
        let mut imported = ScoreEditorState::new_score();
        imported.import_musicxml(&xml).unwrap();
        (n1, xml, imported.score().note_count())
    };
    assert!(xml.contains("<score-partwise"));
    assert_eq!(imported_notes, 4);
    assert_eq!(
        state
            .score_state()
            .unwrap()
            .score()
            .note(first_note)
            .unwrap()
            .midi_pitch(),
        Some(67)
    );
}
