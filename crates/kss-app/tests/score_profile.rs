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

#[test]
fn score_multipart_commands_layout_playback_and_xml_via_shell() {
    let mut state = ShellState::new(ProfileId::Score).unwrap();
    state.execute_command("score.new").unwrap();
    state.execute_command("score.add_part").unwrap();
    state.execute_command("score.add_part").unwrap();
    {
        let score = state.score_state().unwrap();
        assert_eq!(score.score().part_count(), 3);
        let names: Vec<&str> = score.score().parts().map(|p| p.name()).collect();
        assert!(names.contains(&"Part 2"));
        assert!(names.contains(&"Part 3"));
        let layout = score.layout();
        assert_eq!(layout.systems[0].parts.len(), 3);
        assert!(
            layout
                .lines
                .iter()
                .any(|l| format!("{:?}", l.kind) == "Bracket")
        );
        assert!(
            layout
                .lines
                .iter()
                .any(|l| format!("{:?}", l.kind) == "Brace")
        );
    }
    // アクティブパート（Part 3）へ入力し、再生イベントに 3 パート目の音符が出る。
    let part3_id = state.score_state().unwrap().active_part().unwrap();
    {
        let score = state.score_state_mut().unwrap();
        score.set_input_duration(NoteType::Quarter, 0);
        score.set_cursor_tick(0);
        score.insert_pitch(Step::E, 4, None).unwrap();
    }
    let events = state.score_state().unwrap().playback_events();
    assert!(events.iter().any(|e| e.part_id == part3_id));
    // 次パート切替コマンドは先頭パートへ循環する。
    state.execute_command("score.next_part").unwrap();
    let first_part = state
        .score_state()
        .unwrap()
        .score()
        .parts()
        .next()
        .unwrap()
        .id();
    assert_eq!(state.score_state().unwrap().active_part(), Some(first_part));
    // パート削除コマンドは Undo で戻る。
    state.execute_command("score.remove_part").unwrap();
    assert_eq!(state.score_state().unwrap().score().part_count(), 2);
    state.execute_command("score.undo").unwrap();
    assert_eq!(state.score_state().unwrap().score().part_count(), 3);
    // MusicXML 往復で 3 パートが保たれる。
    let xml = state.score_state().unwrap().export_musicxml();
    assert_eq!(xml.matches("<score-part id=").count(), 3);
    assert_eq!(xml.matches("<part id=").count(), 3);
    let mut imported = ScoreEditorState::new_score();
    let report = imported.import_musicxml(&xml).unwrap();
    assert!(report.unsupported_elements.is_empty(), "{report:?}");
    assert_eq!(imported.score().part_count(), 3);
}

#[test]
fn score_t21_commands_part_reorder_pitch_tie_slur_and_input_mode() {
    let mut state = ShellState::new(ProfileId::Score).unwrap();
    state.execute_command("score.new").unwrap();
    state.execute_command("score.add_part").unwrap();
    state.execute_command("score.add_part").unwrap();
    assert_eq!(state.score_state().unwrap().score().part_count(), 3);
    // マニフェストに新コマンドが載っている。
    let commands = state.host().commands_for_active_profile();
    for id in [
        "score.move_part_up",
        "score.move_part_down",
        "score.toggle_tie",
        "score.toggle_slur",
        "score.toggle_note_input",
        "score.pitch_up",
        "score.pitch_down",
    ] {
        assert!(commands.iter().any(|(_, c)| c.id == id), "{id} missing");
    }
    // パート並べ替え（アクティブは最後のパート）→ コマンドで先頭へ寄せ、Undo で戻る。
    state.execute_command("score.move_part_up").unwrap();
    state.execute_command("score.move_part_up").unwrap();
    let first = state
        .score_state()
        .unwrap()
        .score()
        .parts()
        .next()
        .unwrap()
        .id();
    assert_eq!(state.score_state().unwrap().active_part(), Some(first));
    state.execute_command("score.undo").unwrap();
    let first_after_undo = state
        .score_state()
        .unwrap()
        .score()
        .parts()
        .next()
        .unwrap()
        .id();
    assert_ne!(
        state.score_state().unwrap().active_part(),
        Some(first_after_undo)
    );

    // 音符入力モード切替と、選択音符の音高コマンド。
    state.execute_command("score.toggle_note_input").unwrap();
    assert!(state.score_state().unwrap().note_input_mode());
    {
        let score = state.score_state_mut().unwrap();
        score.set_input_duration(NoteType::Quarter, 0);
        score.set_cursor_tick(0);
        score.insert_pitch(Step::C, 4, None).unwrap();
    }
    state.execute_command("score.pitch_up").unwrap();
    let n = state.score_state().unwrap().score().notes().next().unwrap();
    assert_eq!(n.midi_pitch(), Some(62));
    state.execute_command("score.pitch_down").unwrap();
    let n = state.score_state().unwrap().score().notes().next().unwrap();
    assert_eq!(n.midi_pitch(), Some(60));
    // 次の同一音高へタイを付けられる（開始のみでもコマンドは通る）。
    {
        let score = state.score_state_mut().unwrap();
        score.insert_pitch(Step::C, 4, None).unwrap();
        let first_id = score.score().notes().map(|n| n.id()).next().unwrap();
        score.select_note(first_id).unwrap();
    }
    state.execute_command("score.toggle_tie").unwrap();
    let notes: Vec<_> = state.score_state().unwrap().score().notes().collect();
    assert!(notes[0].tie_start());
    state.execute_command("score.toggle_slur").unwrap();
    let notes: Vec<_> = state.score_state().unwrap().score().notes().collect();
    assert!(!notes[0].slurs().is_empty());
}

#[test]
fn score_part_keyboard_selection_adjacent_and_clamps() {
    let mut state = ShellState::new(ProfileId::Score).unwrap();
    state.execute_command("score.add_part").unwrap();
    state.execute_command("score.add_part").unwrap();
    let ids: Vec<_> = state
        .score_state()
        .unwrap()
        .score()
        .parts()
        .map(|p| p.id())
        .collect();
    assert_eq!(ids.len(), 3);
    {
        let score = state.score_state_mut().unwrap();
        score.set_active_part(ids[0]).unwrap();
        assert_eq!(score.select_adjacent_part(1).unwrap(), Some(1));
        assert_eq!(score.active_part(), Some(ids[1]));
        assert_eq!(score.select_adjacent_part(1).unwrap(), Some(2));
        assert_eq!(score.select_adjacent_part(1).unwrap(), Some(2)); // clamp bottom
        assert_eq!(score.select_adjacent_part(-1).unwrap(), Some(1));
        assert_eq!(score.select_adjacent_part(-9).unwrap(), Some(0)); // clamp top
        assert_eq!(score.active_part(), Some(ids[0]));
    }
}
