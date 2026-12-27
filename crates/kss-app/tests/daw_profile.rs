//! DAW プロファイル統合テスト:
//! ピアノロール／プラグインラック／ビット低減パネルがネイティブ実装へ
//! 写像され、ヘッドレス状態経由で DAW コマンドが一巡することと、
//! Score / Retro の既存挙動を壊さないことを検証する。

use kss_app::ShellState;
use kss_app::ui::{PanelKind, panel_kind};
use kss_container_api::{AUDIO_EDITOR, DAW_EDITOR, ProfileId, RETRO_EDITOR, SCORE_EDITOR};

#[test]
fn daw_profile_exposes_native_panels_for_all_daw_contributions() {
    let state = ShellState::new(ProfileId::Daw).unwrap();
    assert!(state.host().is_initialized(DAW_EDITOR));
    assert!(state.host().is_initialized(AUDIO_EDITOR));
    assert!(!state.host().is_initialized(SCORE_EDITOR));

    let panels = state.host().panels_for_active_profile();
    let find = |id: &str| {
        panels
            .iter()
            .find(|(_, p)| p.panel_id == id)
            .map(|(_, p)| p)
    };
    let piano = find("daw-piano-roll").expect("piano roll panel");
    assert_eq!(piano.slot, kss_container_api::PanelSlot::Center);
    assert_eq!(panel_kind("daw-piano-roll"), PanelKind::DawPianoRoll);

    let timeline = find("daw-timeline").expect("timeline panel");
    assert_eq!(timeline.slot, kss_container_api::PanelSlot::Center);
    assert_eq!(panel_kind("daw-timeline"), PanelKind::DawTimeline);

    let mixer = find("daw-mixer").expect("mixer panel");
    assert_eq!(mixer.slot, kss_container_api::PanelSlot::Inspector);
    assert_eq!(panel_kind("daw-mixer"), PanelKind::DawMixer);

    let rack = find("daw-plugin-rack").expect("plugin rack panel");
    assert_eq!(rack.slot, kss_container_api::PanelSlot::Inspector);
    assert_eq!(panel_kind("daw-plugin-rack"), PanelKind::DawPluginRack);

    let bits = find("daw-bit-reduction").expect("bit reduction panel");
    assert_eq!(bits.slot, kss_container_api::PanelSlot::Bottom);
    assert_eq!(panel_kind("daw-bit-reduction"), PanelKind::DawBitReduction);

    // DAW プロファイルの全パネルがプレースホルダに落ちない。
    assert!(
        panels
            .iter()
            .all(|(_, p)| panel_kind(p.panel_id) != PanelKind::Placeholder),
        "DAW panels must all be native: {:?}",
        panels
            .iter()
            .map(|(_, p)| (p.panel_id, panel_kind(p.panel_id)))
            .collect::<Vec<_>>()
    );
    assert_eq!(panel_kind("audio-waveform"), PanelKind::AudioWaveform);
    assert_eq!(panel_kind("audio-inspector"), PanelKind::AudioInspector);
    assert_eq!(panel_kind("unknown-panel"), PanelKind::Placeholder);
}

#[test]
fn daw_profile_commands_cover_piano_roll_plugin_rack_and_bit_fx() {
    let mut state = ShellState::new(ProfileId::Daw).unwrap();
    assert_eq!(state.shortcut_for("daw.undo"), Some("ctrl+z"));
    assert_eq!(state.daw_saved_plugin_states(), 0);
    assert!(state.shortcut_for("daw.split_region").is_none());

    // ピアノロール: 追加→削除→Undo→Redo。
    state.execute_command("daw.add_note").unwrap();
    assert_eq!(state.daw_state().unwrap().notes().len(), 1);
    assert!(state.daw_state().unwrap().selected_note().is_some());
    state.execute_command("daw.delete_note").unwrap();
    assert_eq!(state.daw_state().unwrap().notes().len(), 0);
    state.execute_command("daw.undo").unwrap();
    assert_eq!(state.daw_state().unwrap().notes().len(), 1);
    state.execute_command("daw.redo").unwrap();
    assert_eq!(state.daw_state().unwrap().notes().len(), 0);
    state.execute_command("daw.undo").unwrap();
    assert_eq!(state.daw_state().unwrap().notes().len(), 1);

    // ビット低減: ON/OFF とパラメータ表示内容。
    // T37: 統合既定のビット低減 ON から OFF→ON を往復する。
    let params = state.daw_state().unwrap().bit_reduction().unwrap();
    assert_eq!(params.bit_depth, 8);
    assert_eq!(params.target_sample_rate, 24_000);
    state.execute_command("daw.toggle_bit_reduction").unwrap();
    assert!(state.daw_state().unwrap().bit_reduction().is_none());
    state.execute_command("daw.toggle_bit_reduction").unwrap();
    assert_eq!(state.daw_state().unwrap().bit_reduction(), Some(params));

    // プラグインラック: 挿入・レイテンシ・状態保存・復旧。
    state.execute_command("daw.insert_plugin").unwrap();
    let daw = state.daw_state().unwrap();
    assert_eq!(daw.plugin_chain().len(), 1);
    assert_eq!(daw.total_latency_samples().unwrap(), 0);
    let saved = state.execute_command("daw.save_plugin_state").unwrap();
    assert!(saved.contains('1'));
    assert_eq!(state.daw_saved_plugin_states(), 1);
    let recovered = state.execute_command("daw.recover_plugin").unwrap();
    assert!(recovered.contains('0'));
}

#[test]
fn score_and_retro_profiles_keep_existing_panel_behavior() {
    let score = ShellState::new(ProfileId::Score).unwrap();
    let score_panels = score.host().panels_for_active_profile();
    assert!(
        score_panels
            .iter()
            .all(|(_, p)| !p.panel_id.starts_with("daw-"))
    );
    assert!(
        score_panels
            .iter()
            .all(|(_, p)| panel_kind(p.panel_id) != PanelKind::Placeholder)
    );
    assert_eq!(panel_kind("score-view"), PanelKind::ScoreView);
    assert!(score.score_state().is_some());
    assert!(score.daw_state().is_none());

    // T37: Retro は統合 DAW ワークスペースの後方互換エイリアス。
    let retro = ShellState::new(ProfileId::Retro).unwrap();
    assert_eq!(retro.profile(), Some(ProfileId::Daw));
    assert_eq!(RETRO_EDITOR, DAW_EDITOR);
    assert!(retro.host().is_initialized(DAW_EDITOR));
    assert!(retro.host().is_initialized(AUDIO_EDITOR));
    assert!(retro.retro_state().is_some());
    assert!(retro.daw_state().is_some());
    let retro_panels = retro.host().panels_for_active_profile();
    assert!(
        retro_panels
            .iter()
            .any(|(_, p)| p.panel_id == "daw-timeline")
    );
    assert!(
        retro_panels
            .iter()
            .any(|(_, p)| p.panel_id == "daw-pattern")
    );
    assert!(
        retro_panels
            .iter()
            .any(|(_, p)| p.panel_id == "daw-keyboard")
    );
    assert!(
        retro_panels
            .iter()
            .all(|(_, p)| p.panel_id != "retro-keyboard")
    );
    // 統合後もネイティブパネル（プレースホルダではない）。
    assert!(
        retro_panels
            .iter()
            .all(|(_, p)| panel_kind(p.panel_id) != PanelKind::Placeholder)
    );
    assert_eq!(panel_kind("daw-pattern"), PanelKind::RetroView);
    assert_eq!(panel_kind("retro-view"), PanelKind::RetroView);
}
