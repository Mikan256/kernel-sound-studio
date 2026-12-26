//! Retro プロファイル統合テスト:
//! 実体コンテナ（ピアノロール MIDI＋SFZ 音源＋ビット低減）、コマンドバス、
//! SFZ 未指定・不在の明示エラー、実 sfizz_render がある環境での非無音レンダ。

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use kss_app::ShellState;
use kss_app::ui::{PanelKind, panel_kind};
use kss_container_api::{AUDIO_EDITOR, DAW_EDITOR, ProfileId, RETRO_EDITOR, SCORE_EDITOR};
use kss_engine::{encode_wav_pcm16, reference_tone, resolve_sfizz_render};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("kss-retro-{}-{tag}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_fixture(dir: &Path) -> PathBuf {
    let tone = reference_tone(48_000, 1, 24_000, 440.0).unwrap();
    std::fs::write(dir.join("tone.wav"), encode_wav_pcm16(&tone)).unwrap();
    let sfz = dir.join("instrument.sfz");
    std::fs::write(
        &sfz,
        "<region> sample=tone.wav lokey=0 hikey=127 pitch_keycenter=60\n",
    )
    .unwrap();
    sfz
}

#[test]
fn retro_profile_uses_real_container_and_native_panel() {
    let state = ShellState::new(ProfileId::Retro).unwrap();
    assert_eq!(state.profile(), Some(ProfileId::Retro));
    assert!(state.host().is_initialized(RETRO_EDITOR));
    assert!(state.host().is_initialized(AUDIO_EDITOR));
    assert!(!state.host().is_initialized(DAW_EDITOR));
    assert!(!state.host().is_initialized(SCORE_EDITOR));
    assert!(state.retro_state().is_some());
    assert!(state.loaded_assets().contains(&"retro-palette"));

    let panels = state.host().panels_for_active_profile();
    assert!(panels.iter().any(|(_, p)| p.panel_id == "retro-view"));
    assert!(
        panels
            .iter()
            .all(|(_, p)| panel_kind(p.panel_id) != PanelKind::Placeholder)
    );
    assert_eq!(panel_kind("retro-view"), PanelKind::RetroView);

    let commands = state.host().commands_for_active_profile();
    for id in [
        "retro.add_note",
        "retro.delete_note",
        "retro.undo",
        "retro.redo",
        "retro.toggle_bit_reduction",
    ] {
        assert!(
            commands.iter().any(|(_, c)| c.id == id),
            "missing command {id}"
        );
    }
}

#[test]
fn retro_commands_edit_notes_bit_reduction_and_report_sfz_errors() {
    let mut state = ShellState::new(ProfileId::Retro).unwrap();
    assert!(state.retro_state().unwrap().bit_reduction().is_some());

    state.execute_command("retro.add_note").unwrap();
    assert_eq!(state.retro_state().unwrap().notes().len(), 1);
    state.execute_command("retro.delete_note").unwrap();
    assert_eq!(state.retro_state().unwrap().notes().len(), 0);
    state.execute_command("retro.undo").unwrap();
    assert_eq!(state.retro_state().unwrap().notes().len(), 1);
    state.execute_command("retro.redo").unwrap();
    assert_eq!(state.retro_state().unwrap().notes().len(), 0);
    state.execute_command("retro.undo").unwrap();
    assert_eq!(state.retro_state().unwrap().notes().len(), 1);

    // SFZ 未指定・不在は明示エラー（現在の設定は変わらない）。
    let missing = state
        .set_retro_sfz_file(Path::new("/no/such/instrument.sfz"))
        .unwrap_err();
    assert!(
        missing.contains("SFZ") && missing.contains("not found"),
        "{missing}"
    );
    let empty = state.set_retro_sfz_file(Path::new("")).unwrap_err();
    assert!(empty.contains("SFZ"), "{empty}");
    let err = state
        .retro_state_mut()
        .unwrap()
        .build_playback()
        .expect_err("playback without SFZ must fail");
    assert!(err.contains("SFZ"), "{err}");

    // ビット低減の ON/OFF とパラメータ。
    state.execute_command("retro.toggle_bit_reduction").unwrap();
    assert!(state.retro_state().unwrap().bit_reduction().is_none());
    state.execute_command("retro.toggle_bit_reduction").unwrap();
    let params = state.retro_state().unwrap().bit_reduction().unwrap();
    assert_eq!(params.bit_depth, 8);
    assert_eq!(params.target_sample_rate, 24_000);
}

#[test]
fn retro_real_sfizz_render_is_nonsilent_or_skips_with_reason() {
    let mut state = ShellState::new(ProfileId::Retro).unwrap();
    state.execute_command("retro.add_note").unwrap();
    let dir = temp_dir("sfz");
    let sfz = write_fixture(&dir);

    if let Err(e) = resolve_sfizz_render() {
        eprintln!("SKIP retro_real_sfizz_render_is_nonsilent_or_skips_with_reason: {e}");
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    state.set_retro_sfz_file(&sfz).unwrap();
    assert_eq!(state.retro_state().unwrap().sfz_path(), Some(sfz.as_path()));

    let buffer = state
        .retro_state()
        .unwrap()
        .render_preview_buffer(48_000)
        .expect("retro sfz render");
    assert_eq!(buffer.frames(), 48_000);
    assert!(!buffer.is_silent(), "retro SFZ render must be non-silent");
    assert!(buffer.peak() > 0.01, "peak {}", buffer.peak());

    // 解除後は再び明確なエラー。
    state.execute_command("retro.clear_sfz").unwrap();
    let err = state
        .retro_state_mut()
        .unwrap()
        .build_playback()
        .expect_err("cleared SFZ must fail");
    assert!(err.contains("SFZ"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn daw_sfz_setting_reports_missing_and_requires_sfz_for_note_playback() {
    let mut state = ShellState::new(ProfileId::Daw).unwrap();
    state.execute_command("daw.add_note").unwrap();
    let missing = state
        .set_daw_sfz_file(Path::new("/no/such/instrument.sfz"))
        .unwrap_err();
    assert!(
        missing.contains("SFZ") && missing.contains("not found"),
        "{missing}"
    );
    let err = state
        .daw_state_mut()
        .unwrap()
        .build_playback()
        .expect_err("daw note playback without SFZ must fail");
    assert!(err.contains("SFZ"), "{err}");
    state.execute_command("daw.clear_sfz").unwrap();
}

#[test]
fn retro_project_roundtrip_preserves_midi_notes() {
    let dir = temp_dir("project");
    let path = dir.join("retro.kssproj");
    let mut state = ShellState::new(ProfileId::Retro).unwrap();
    state.execute_command("retro.add_note").unwrap();
    assert_eq!(state.retro_state().unwrap().notes().len(), 1);
    state.save_project_file(&path).unwrap();

    let mut fresh = ShellState::new(ProfileId::Retro).unwrap();
    let report = fresh.load_project_file(&path).unwrap();
    assert!(report.retro_document_title.is_some());
    assert_eq!(fresh.profile(), Some(ProfileId::Retro));
    assert_eq!(fresh.retro_state().unwrap().notes().len(), 1);
    assert_eq!(fresh.retro_state().unwrap().notes()[0].pitch, 60);
    let _ = std::fs::remove_dir_all(&dir);
}
