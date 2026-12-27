//! T18 リアルタイム試聴のヘッドレス統合テスト:
//! 画面鍵盤の押下／離し、Null 出力経由の発音公開、MIDI 状態の非失敗継続、
//! DAW/Retro へのパネル寄与（Score には出さない）。

use std::time::{Duration, Instant};

use kss_app::ShellState;
use kss_app::ui::{PanelKind, panel_kind};
use kss_audio_output::RealTimeOutput;
use kss_container_api::{PanelSlot, ProfileId};

fn wait_until_active(state: &mut ShellState, note: u8, want_active: bool) {
    let start = Instant::now();
    loop {
        let _ = state.tick_preview(0);
        if state.live_active_notes().contains(&note) == want_active {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "timed out waiting for note {note} active={want_active}; active={:?}",
            state.live_active_notes()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn daw_keyboard_audition_reaches_pump_and_releases() {
    let mut state = ShellState::new(ProfileId::Daw).unwrap();
    state.attach_audio_output(RealTimeOutput::new_null());
    state.keyboard_press(60, 100).unwrap();
    assert!(state.keyboard().is_pressed(60));
    wait_until_active(&mut state, 60, true);
    state.keyboard_release(60).unwrap();
    assert!(!state.keyboard().is_pressed(60));
    wait_until_active(&mut state, 60, false);
    // MIDI はデバイスが無くても失敗せず状態ラベルを返す。
    let status = state.try_start_midi_input();
    assert!(status.starts_with("midi"), "{status}");
    assert_eq!(state.midi_input_status(), status.as_str());
    state.keyboard_press(64, 90).unwrap();
    state.keyboard_press(67, 90).unwrap();
    let released = state.keyboard_release_all();
    assert_eq!(released, vec![64, 67]);
    state.set_live_gain_db(-6.0).unwrap();
    assert_eq!(state.live_gain_db(), -6.0);
    state.set_live_gain_db(0.0).unwrap();
    assert!(state.detach_audio_output().is_some());
}

#[test]
fn retro_keyboard_audition_reaches_pump() {
    let mut state = ShellState::new(ProfileId::Retro).unwrap();
    state.attach_audio_output(RealTimeOutput::new_null());
    state.keyboard_press(69, 100).unwrap();
    wait_until_active(&mut state, 69, true);
    state.keyboard_release(69).unwrap();
    wait_until_active(&mut state, 69, false);
    assert!(state.detach_audio_output().is_some());
}

#[test]
fn keyboard_without_output_tracks_state_and_midi_is_not_attached() {
    let mut state = ShellState::new(ProfileId::Daw).unwrap();
    state.keyboard_press(60, 100).unwrap();
    assert!(state.keyboard().is_pressed(60));
    assert!(state.live_active_notes().is_empty());
    let status = state.try_start_midi_input();
    assert!(status.contains("not attached"), "{status}");
    state.keyboard_release(60).unwrap();
    assert!(state.keyboard_press(200, 100).is_err());
    assert!(state.keyboard_release(200).is_err());
}

/// T24 実機確認用（既定では無効）: 画面鍵盤の押下／離しが実 cpal 出力の
/// ポンプへ届き、コールバック／レンダエラーが立たないことを確認する。
/// `cargo test -p kss-app --test realtime_keyboard -- --ignored`
#[test]
#[ignore = "requires a real output device and listening check"]
fn cpal_real_device_keyboard_audition() {
    let mut state = ShellState::new(ProfileId::Daw).unwrap();
    state.attach_audio_output(RealTimeOutput::new_cpal().expect("cpal default device"));
    assert!(
        !state.audio_output_kind().unwrap().is_null(),
        "expected cpal device, got {:?}",
        state.audio_output_kind()
    );
    state.keyboard_press(60, 100).unwrap();
    assert!(state.keyboard().is_pressed(60));
    wait_until_active(&mut state, 60, true);
    state.keyboard_release(60).unwrap();
    assert!(!state.keyboard().is_pressed(60));
    wait_until_active(&mut state, 60, false);
    let snap = state.audio_output_snapshot().expect("output snapshot");
    assert!(!snap.has_error, "realtime output errored: {snap:?}");
    // MIDI 状態はデバイス有無にかかわらず失敗せずラベルを返す。
    let status = state.try_start_midi_input();
    assert!(status.starts_with("midi"), "{status}");
    assert!(state.detach_audio_output().is_some());
}

#[test]
fn keyboard_panels_exist_for_daw_and_retro_only() {
    for profile in [ProfileId::Daw, ProfileId::Retro] {
        let state = ShellState::new(profile).unwrap();
        let panels = state.host().panels_for_active_profile();
        let found = panels.iter().find(|(_, p)| p.panel_id == "daw-keyboard");
        let found = found.unwrap_or_else(|| panic!("daw-keyboard panel missing"));
        assert_eq!(found.1.slot, PanelSlot::Bottom);
        assert_eq!(panel_kind("daw-keyboard"), PanelKind::ScreenKeyboard);
        // 統合により Retro 専用の重複鍵盤パネルは持たない。
        assert!(panels.iter().all(|(_, p)| p.panel_id != "retro-keyboard"));
    }
    let score = ShellState::new(ProfileId::Score).unwrap();
    let panels = score.host().panels_for_active_profile();
    assert!(
        panels
            .iter()
            .all(|(_, p)| p.panel_id != "daw-keyboard" && p.panel_id != "retro-keyboard")
    );
}
