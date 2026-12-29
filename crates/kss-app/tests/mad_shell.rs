//! 音MAD のシェル統合テスト:
//! ShellState の MAD API（取込・自動スライス・編集・Undo/Redo・レンダ/書出・
//! 波形ピーク）、実時間出力でのスライス／パターン試聴、`daw_settings.mad` の
//! プロジェクト保存・復元・検証、v1/v2 互換を一巡する。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use kss_app::ShellState;
use kss_audio_output::RealTimeOutput;
use kss_container_api::ProfileId;
use kss_container_daw::{MadSliceUpdate, MadStepUpdate};
use kss_engine::{AudioBuffer, decode_wav, encode_wav_pcm16, read_wav_file};
use serde_json::Value;

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "kss-mad-shell-{}-{tag}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn constant_wav(sr: u32, frames: usize, value: f32) -> Vec<u8> {
    let mut buffer = AudioBuffer::new(sr, 1, frames).unwrap();
    buffer.samples_mut().fill(value);
    encode_wav_pcm16(&buffer)
}

/// 48 kHz / mono / 1 秒: 0.0..0.2 無音、0.2..0.5 有音、0.5..0.8 無音、0.8..1.0 有音。
fn two_hit_wav() -> Vec<u8> {
    let sr = 48_000u32;
    let mut source = AudioBuffer::new(sr, 1, sr as usize).unwrap();
    for (frame, sample) in source.samples_mut().iter_mut().enumerate() {
        let t = frame as f64 / sr as f64;
        let loud = (0.2..0.5).contains(&t) || t >= 0.8;
        *sample = if loud { 0.4 } else { 0.0 };
    }
    encode_wav_pcm16(&source)
}

fn wait_for_output(
    state: &mut ShellState,
    pred: impl Fn(&kss_audio_output::OutputSnapshot) -> bool,
) {
    let start = Instant::now();
    loop {
        let _ = state.tick_preview(0);
        let snap = state.audio_output_snapshot().expect("output snapshot");
        if pred(&snap) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "timed out waiting for output state; last snapshot: {snap:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn mad_shell_import_peaks_auto_slice_and_errors_keep_state() {
    let mut state = ShellState::new(ProfileId::Daw).unwrap();
    let empty = state.mad_state().unwrap().clone();
    assert!(empty.slices.is_empty());
    assert_eq!(empty.pattern.bpm, 120.0);
    assert!(
        ShellState::new(ProfileId::Score)
            .unwrap()
            .mad_state()
            .is_none()
    );

    // 読込・デコード失敗は状態も未保存ヒントも変えない。
    let fingerprint = state.content_fingerprint();
    assert!(
        state
            .mad_import_audio_file(Path::new("/definitely/missing/kss.wav"))
            .is_err()
    );
    assert!(
        state
            .mad_import_audio_bytes("broken.wav", b"not audio".to_vec(), None)
            .is_err()
    );
    assert_eq!(state.mad_state().unwrap(), &empty);
    assert_eq!(state.content_fingerprint(), fingerprint);
    assert!(!state.has_unsaved_hint());
    assert!(!state.is_dirty());

    let bytes = two_hit_wav();
    let path = temp_dir("import").join("hit.wav");
    std::fs::write(&path, &bytes).unwrap();
    let slice = state.mad_import_audio_file(&path).unwrap();
    assert_eq!(slice.as_str(), "s1");
    assert_eq!(state.mad_state().unwrap().slices.len(), 1);
    assert!(state.is_dirty());
    assert!(state.has_unsaved_hint());
    let media_id = state.mad_state().unwrap().slice(&slice).unwrap().media_id;

    let peaks = state.mad_peaks(media_id, 16).unwrap();
    assert_eq!(peaks.len(), 16);
    assert!(peaks.iter().any(|p| p.abs_max() > 0.3));
    assert_eq!(state.mad_source_peaks(media_id, 8).unwrap().len(), 8);

    let ranges = state.mad_source_ranges(media_id, -45.0, 100.0).unwrap();
    assert_eq!(ranges.len(), 2);

    let ids = state.mad_auto_slice(-45.0, 100.0).unwrap();
    assert_eq!(ids.len(), 2);
    assert_eq!(state.mad_state().unwrap().slices.len(), 3);
    assert_eq!(state.mad_state().unwrap().slices[1].name, "hit.wav #1");
    assert!(state.mad_undo());
    assert_eq!(state.mad_state().unwrap().slices.len(), 1);
    assert!(state.mad_redo());
    assert_eq!(state.mad_state().unwrap().slices.len(), 3);

    // 不正パラメータ・失敗は状態/履歴を保持。
    let snapshot = state.mad_state().unwrap().clone();
    let json_before = state.daw_state().unwrap().mad_to_json();
    let undo_len = state.mad_state().unwrap().undo_len();
    assert!(state.mad_auto_slice(0.0, 100.0).is_err());
    assert!(state.mad_set_bpm(f64::NAN).is_err());
    assert!(state.mad_assign_pad(8, Some(slice.clone())).is_err());
    assert!(state.mad_toggle_step(16, None).is_err());
    assert!(
        state
            .mad_update_slice(
                &slice,
                MadSliceUpdate {
                    end: Some(0),
                    ..Default::default()
                }
            )
            .is_err()
    );
    assert_eq!(state.mad_state().unwrap(), &snapshot);
    assert_eq!(state.daw_state().unwrap().mad_to_json(), json_before);
    assert_eq!(state.mad_state().unwrap().undo_len(), undo_len);

    let _ = std::fs::remove_file(&path);
}

#[test]
fn mad_shell_slice_pad_pattern_bpm_undo_redo_and_split() {
    let mut state = ShellState::new(ProfileId::Daw).unwrap();
    assert_eq!(state.shortcut_for("mad.undo"), Some("ctrl+z"));
    assert_eq!(state.shortcut_for("mad.redo"), Some("ctrl+shift+z"));

    let bytes = constant_wav(48_000, 4_800, 0.25);
    let s1 = state
        .mad_import_audio_bytes("one.wav", bytes.clone(), None)
        .unwrap();
    let s2 = state
        .mad_import_audio_bytes("two.wav", bytes, None)
        .unwrap();
    assert_eq!(s2.as_str(), "s2");

    state
        .mad_update_slice(
            &s1,
            MadSliceUpdate {
                name: Some("renamed.wav".into()),
                pitch: Some(5),
                stretch: Some(1.5),
                reverse: Some(true),
                gain_db: Some(-3.0),
                fade_in: Some(10),
                fade_out: Some(20),
                normalize: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    let updated = state.mad_state().unwrap().slice(&s1).unwrap();
    assert_eq!(updated.pitch, 5);
    assert_eq!(updated.name, "renamed.wav");
    assert!(updated.reverse);

    state.mad_select_slice(Some(s1.clone())).unwrap();
    state.mad_select_step(3).unwrap();
    state.mad_toggle_step(0, None).unwrap();
    assert!(state.mad_state().unwrap().pattern.steps[0].on);
    assert_eq!(
        state.mad_state().unwrap().pattern.steps[0].slice.as_ref(),
        Some(&s1)
    );
    state
        .mad_update_step(
            0,
            MadStepUpdate {
                pitch: Some(2),
                velocity: Some(64),
                ..Default::default()
            },
        )
        .unwrap();
    state.mad_set_step_slice(1, Some(s2.clone())).unwrap();
    state.mad_set_step_pitch(1, -3).unwrap();
    state.mad_set_step_velocity(1, 80).unwrap();
    state.mad_set_step_on(1, true).unwrap();
    state.mad_assign_pad(0, Some(s1.clone())).unwrap();
    state.mad_set_bpm(140.0).unwrap();
    assert_eq!(state.mad_state().unwrap().pattern.bpm, 140.0);
    assert_eq!(state.mad_state().unwrap().pattern.selected_step, 3);

    // スライス削除は参照を原子的に解除し、1 Undo で復元する。
    state.mad_delete_slice(&s1).unwrap();
    let mad = state.mad_state().unwrap();
    assert!(mad.slice(&s1).is_none());
    assert_eq!(mad.pads[0], None);
    assert_eq!(mad.pattern.steps[0].slice, None);
    assert!(!mad.pattern.steps[0].on);
    assert!(state.mad_undo());
    let mad = state.mad_state().unwrap();
    assert_eq!(mad.slice(&s1).unwrap().name, "renamed.wav");
    assert_eq!(mad.pads[0], Some(s1.clone()));
    assert_eq!(mad.pattern.steps[0].slice, Some(s1.clone()));
    assert!(mad.pattern.steps[0].on);
    assert!(state.mad_redo());
    assert!(state.mad_state().unwrap().slice(&s1).is_none());
    assert!(state.mad_undo());

    // 分割は 1 履歴で新しいスライスを作る。
    let before_split = state.mad_state().unwrap().clone();
    let new_id = state.mad_split_slice(&s2, 2_400).unwrap();
    assert_eq!(state.mad_state().unwrap().slices.len(), 3);
    assert_eq!(
        state.mad_state().unwrap().slice(&new_id).unwrap().start,
        2_400
    );
    assert_eq!(state.mad_state().unwrap().slice(&s2).unwrap().end, 2_400);
    assert!(state.mad_undo());
    assert_eq!(state.mad_state().unwrap(), &before_split);

    // 削除 Undo 後の選択スライスは保持されないため、改めて選択してから編集する。
    state.mad_select_slice(Some(s1.clone())).unwrap();
    // clear pattern と Undo/Redo。
    state.mad_clear_pattern().unwrap();
    assert!(
        state
            .mad_state()
            .unwrap()
            .pattern
            .steps
            .iter()
            .all(|s| !s.on)
    );
    assert!(state.mad_undo());
    assert!(state.mad_state().unwrap().pattern.steps[0].on);

    // コマンド経由の Undo/Redo も同じ履歴へ届く。
    state.execute_command("mad.pattern_toggle").unwrap();
    assert!(state.mad_state().unwrap().pattern.steps[3].on);
    state.execute_command("mad.undo").unwrap();
    assert!(!state.mad_state().unwrap().pattern.steps[3].on);
    state.execute_command("mad.redo").unwrap();
    assert!(state.mad_state().unwrap().pattern.steps[3].on);

    // Redo は新規編集で破棄される。
    assert!(state.mad_undo());
    assert!(state.mad_can_redo());
    state.mad_set_bpm(150.0).unwrap();
    assert!(!state.mad_can_redo());
    assert!(!state.mad_redo());
}

#[test]
fn mad_shell_render_export_and_preview_preserve_on_refresh() {
    let mut state = ShellState::new(ProfileId::Daw).unwrap();
    let bytes = constant_wav(48_000, 48_000, 0.25);
    let slice = state
        .mad_import_audio_bytes("tone.wav", bytes, None)
        .unwrap();
    state.mad_select_slice(Some(slice.clone())).unwrap();
    state.mad_toggle_step(0, Some(slice.clone())).unwrap();
    state.mad_set_step_velocity(0, 127).unwrap();
    state.mad_set_bpm(120.0).unwrap();

    let rendered = state.mad_render_slice(&slice).unwrap();
    assert_eq!(rendered.channels(), 2);
    assert_eq!(rendered.sample_rate(), 48_000);
    assert_eq!(rendered.frames(), 48_000);
    assert!(!rendered.is_silent());
    assert_eq!(rendered, state.mad_render_slice(&slice).unwrap());

    let pattern = state.mad_render_pattern(1).unwrap();
    assert_eq!(pattern.channels(), 2);
    assert_eq!(pattern.frames(), 96_000);
    assert_eq!(pattern, state.mad_render_pattern(1).unwrap());
    assert!(state.mad_render_pattern(0).is_err());
    assert!(state.mad_render_pattern(65).is_err());

    let dir = temp_dir("export");
    let path = dir.join("mad.wav");
    std::fs::write(&path, b"existing").unwrap();
    assert!(state.mad_export_wav(0, &path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"existing");
    let label = state.mad_export_wav(1, &path).unwrap();
    assert!(label.contains("mad.wav"), "{label}");
    let first = std::fs::read(&path).unwrap();
    assert_eq!(&first[0..4], b"RIFF");
    assert_eq!(&first[8..12], b"WAVE");
    let decoded = decode_wav(&first).unwrap();
    assert_eq!(decoded.frames(), 96_000);
    assert!(!decoded.is_silent());
    state.mad_export_wav(1, &path).unwrap();
    assert_eq!(first, std::fs::read(&path).unwrap());
    assert_eq!(decoded, read_wav_file(&path).unwrap());

    // 出力未接続では試聴はエラーになり、MAD 状態は変わらない。
    let mad_before = state.mad_state().unwrap().clone();
    assert!(state.mad_preview_slice(&slice).is_err());
    assert!(state.mad_preview_pattern(1).is_err());
    assert_eq!(state.mad_state().unwrap(), &mad_before);

    state.attach_audio_output(RealTimeOutput::new_null());
    state.mad_preview_slice(&slice).unwrap();
    wait_for_output(&mut state, |s| {
        s.has_source && s.playing && s.position.get() > 0
    });
    state.mad_stop_preview().unwrap();
    let stopped = state.audio_output_snapshot().unwrap();
    assert!(!stopped.playing);
    assert!(stopped.has_source);

    state.mad_preview_pattern(1).unwrap();
    wait_for_output(&mut state, |s| {
        s.has_source && s.playing && s.position.get() > 0
    });
    // 通常の編集リフレッシュ（DAW 編集通知／MAD 編集）で音MAD 試聴音源を
    // DAW/音声の音源へ差し替えず、そのまま維持する。
    let pos_before = state.audio_output_snapshot().unwrap().position.get();
    state.notify_daw_edit();
    state.mad_set_bpm(121.0).unwrap();
    wait_for_output(&mut state, |s| {
        s.has_source && s.playing && s.position.get() > pos_before
    });
    state.mad_stop_preview().unwrap();
    assert!(!state.audio_output_snapshot().unwrap().playing);
    assert!(state.detach_audio_output().is_some());
    // 切断後の試聴はエラー。
    assert!(state.mad_preview_slice(&slice).is_err());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mad_project_persistence_roundtrip_missing_invalid_and_v1_compat() {
    let dir = temp_dir("project");
    let project_path = dir.join("mad.kssproj");
    let bytes = constant_wav(48_000, 2_400, 0.2);

    let mut state = ShellState::new(ProfileId::Daw).unwrap();
    let slice = state
        .mad_import_audio_bytes("json.wav", bytes.clone(), None)
        .unwrap();
    let media_id = state.mad_state().unwrap().slice(&slice).unwrap().media_id;
    state
        .mad_update_slice(
            &slice,
            MadSliceUpdate {
                pitch: Some(-2),
                stretch: Some(1.25),
                reverse: Some(true),
                fade_in: Some(4),
                normalize: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    state.mad_assign_pad(3, Some(slice.clone())).unwrap();
    state.mad_toggle_step(0, Some(slice.clone())).unwrap();
    state
        .mad_update_step(
            0,
            MadStepUpdate {
                pitch: Some(4),
                velocity: Some(77),
                ..Default::default()
            },
        )
        .unwrap();
    state.mad_set_bpm(133.0).unwrap();
    state.mad_select_step(5).unwrap();
    state.save_project_file(&project_path).unwrap();

    let saved: Value =
        serde_json::from_str(&std::fs::read_to_string(&project_path).unwrap()).unwrap();
    assert_eq!(saved["version"], 2);
    assert_eq!(saved["daw_settings"]["mad"]["version"], 1);
    assert_eq!(
        saved["daw_settings"]["mad"]["slices"][0]["media_id"],
        media_id.to_hex()
    );
    assert_eq!(saved["daw_settings"]["mad"]["pads"][3], slice.as_str());
    assert_eq!(saved["daw_settings"]["mad"]["pattern"]["selected_step"], 5);
    let saved_mad = state.daw_state().unwrap().mad_to_json();

    // 保存→再起動想定→復元。履歴は空になる。
    let mut fresh = ShellState::new(ProfileId::Daw).unwrap();
    let report = fresh.load_project_file(&project_path).unwrap();
    assert_eq!(report.version, 2);
    assert_eq!(fresh.daw_state().unwrap().mad_to_json(), saved_mad);
    assert!(!fresh.mad_can_undo());
    assert!(!fresh.mad_can_redo());
    assert!(!fresh.is_dirty());

    // v2 で mad が欠落/null なら空の既定状態として読み込む（現在の編集は置換）。
    let mut missing = saved.clone();
    missing["daw_settings"]
        .as_object_mut()
        .unwrap()
        .remove("mad");
    let mut fresh_missing = ShellState::new(ProfileId::Daw).unwrap();
    fresh_missing
        .mad_import_audio_bytes("old.wav", bytes.clone(), None)
        .unwrap();
    fresh_missing
        .load_project_str(&serde_json::to_string(&missing).unwrap(), None)
        .unwrap();
    let default_mad = fresh_missing.daw_state().unwrap().mad_to_json();
    assert_eq!(default_mad["version"], 1);
    assert!(fresh_missing.mad_state().unwrap().slices.is_empty());
    assert_eq!(
        fresh_missing.mad_state().unwrap().pads,
        std::array::from_fn(|_| None)
    );
    assert_eq!(fresh_missing.mad_state().unwrap().pattern.bpm, 120.0);

    let mut null_mad = saved.clone();
    null_mad["daw_settings"]["mad"] = Value::Null;
    let mut fresh_null = ShellState::new(ProfileId::Daw).unwrap();
    fresh_null
        .load_project_str(&serde_json::to_string(&null_mad).unwrap(), None)
        .unwrap();
    assert!(fresh_null.mad_state().unwrap().slices.is_empty());

    // 不正な mad は読込全体を失敗させ、現在の編集を一切変更しない。
    let mut broken = saved.clone();
    broken["daw_settings"]["mad"]["version"] = serde_json::json!(2);
    let before = fresh.mad_state().unwrap().clone();
    let before_fp = fresh.content_fingerprint();
    let err = fresh
        .load_project_str(&serde_json::to_string(&broken).unwrap(), None)
        .unwrap_err();
    assert!(err.contains("mad"), "{err}");
    assert_eq!(fresh.mad_state().unwrap(), &before);
    assert_eq!(fresh.content_fingerprint(), before_fp);

    let mut broken = saved.clone();
    broken["daw_settings"]["mad"]["pattern"]["steps"][0]["velocity"] = serde_json::json!(0);
    let err = fresh
        .load_project_str(&serde_json::to_string(&broken).unwrap(), None)
        .unwrap_err();
    assert!(err.contains("mad"), "{err}");
    assert_eq!(fresh.mad_state().unwrap(), &before);

    let mut broken = saved.clone();
    broken["daw_settings"]["mad"]["pads"][0] = serde_json::json!("s999");
    let err = fresh
        .load_project_str(&serde_json::to_string(&broken).unwrap(), None)
        .unwrap_err();
    assert!(err.contains("mad"), "{err}");
    assert_eq!(fresh.mad_state().unwrap(), &before);
    assert_eq!(fresh.content_fingerprint(), before_fp);

    // v1（設定スロット無し）は現行どおり読み込め、現在の設定（MAD 含む）を保持する。
    let mut v1 = saved.clone();
    v1["version"] = serde_json::json!(1);
    v1.as_object_mut().unwrap().remove("daw_settings");
    v1.as_object_mut().unwrap().remove("retro_settings");
    let mut fresh_v1 = ShellState::new(ProfileId::Daw).unwrap();
    // 同じ WAV を現在状態にも取り込んでおく（MediaId は内容ハッシュで一致）。
    fresh_v1
        .mad_import_audio_bytes("keep.wav", bytes, None)
        .unwrap();
    let kept = fresh_v1.daw_state().unwrap().mad_to_json();
    let report = fresh_v1
        .load_project_str(&serde_json::to_string(&v1).unwrap(), Some(&dir))
        .unwrap();
    assert_eq!(report.version, 1);
    assert_eq!(fresh_v1.daw_state().unwrap().mad_to_json(), kept);
    assert!(fresh_v1.mad_state().unwrap().slices[0].name == "keep.wav");

    let _ = std::fs::remove_dir_all(&dir);
}
