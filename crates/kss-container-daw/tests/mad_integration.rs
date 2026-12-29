//! kss-mad の DawState 統合テスト:
//! WAV 取り込み（非破壊 MediaStore）、自動スライス、スライス/パッド/パターン編集と
//! Undo/Redo、レンダリング・WAV 書出、JSON 永続化の原子性。

use std::path::{Path, PathBuf};

use kss_container_daw::{
    DawState, FrameRange, MadPeak, MadSliceUpdate, MadStepUpdate, PluginHost, SliceId,
};
use kss_core::MediaId;
use kss_engine::{AudioBuffer, decode_wav, encode_wav_pcm16, read_wav_file};

fn new_daw() -> DawState {
    DawState::with_plugin_host(PluginHost::in_process())
}

fn temp_path(tag: &str, ext: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "kss-daw-mad-{tag}-{}-{nanos}.{ext}",
        std::process::id()
    ))
}

/// 48 kHz / mono / 1 秒: 0.0..0.2 無音、0.2..0.5 有音、0.5..0.8 無音、0.8..1.0 有音。
fn two_hit_wav() -> (AudioBuffer, Vec<u8>) {
    let sr = 48_000u32;
    let mut source = AudioBuffer::new(sr, 1, sr as usize).unwrap();
    for (frame, sample) in source.samples_mut().iter_mut().enumerate() {
        let t = frame as f64 / sr as f64;
        let loud = (0.2..0.5).contains(&t) || t >= 0.8;
        *sample = if loud { 0.4 } else { 0.0 };
    }
    let bytes = encode_wav_pcm16(&source);
    (source, bytes)
}

fn constant_wav(sr: u32, frames: usize, value: f32) -> Vec<u8> {
    let mut buffer = AudioBuffer::new(sr, 2, frames).unwrap();
    buffer.samples_mut().fill(value);
    encode_wav_pcm16(&buffer)
}

#[test]
fn wav_import_creates_whole_slice_and_keeps_media_non_destructive() {
    let (source, bytes) = two_hit_wav();
    let mut daw = new_daw();
    let slice_id = daw
        .mad_import_audio_bytes("hit.wav", bytes.clone(), Some("/tmp/hit.wav".into()))
        .unwrap();
    assert_eq!(slice_id, SliceId::new("s1"));
    assert_eq!(daw.mad().slices.len(), 1);
    let slice_media_id = daw.mad().slice(&slice_id).unwrap().media_id;
    let slice = daw.mad().slice(&slice_id).unwrap();
    assert_eq!(slice.start, 0);
    assert_eq!(slice.end, source.frames() as u64);
    assert_eq!(slice.name, "hit.wav");
    assert_eq!(daw.mad().selected_slice.as_ref(), Some(&slice_id));

    // 原本バイト列は MediaStore にそのまま保持され、メタデータも一致する。
    let store = daw.document().media_store();
    assert!(store.contains(slice.media_id));
    assert_eq!(store.bytes(slice.media_id).unwrap(), bytes.as_slice());
    let record = store.get(slice.media_id).unwrap();
    assert_eq!(record.sample_rate(), Some(48_000));
    assert_eq!(record.channels(), 1);
    assert_eq!(record.frame_count(), Some(source.frames() as u64));
    assert_eq!(record.source_path(), Some("/tmp/hit.wav"));
    let before = daw.mad().clone();

    // Undo はスライス追加だけを取り消し、MediaStore の原本は保持する。
    assert!(daw.mad_undo());
    assert!(daw.mad().slices.is_empty());
    assert!(daw.document().media_store().contains(slice_media_id));
    assert!(daw.mad_redo());
    assert_eq!(daw.mad().slices.len(), 1);
    assert_eq!(daw.mad().slices[0].id, before.slices[0].id);
    assert_eq!(slice_media_id, before.slices[0].media_id);
}

#[test]
fn mad_import_file_and_decode_errors_keep_state() {
    let (_source, bytes) = two_hit_wav();
    let path = temp_path("import", "wav");
    std::fs::write(&path, &bytes).unwrap();

    let mut daw = new_daw();
    let id = daw.mad_import_audio_file(&path).unwrap();
    assert_eq!(daw.mad().slice(&id).unwrap().end, 48_000);
    let record = daw
        .document()
        .media_store()
        .get(daw.mad().slice(&id).unwrap().media_id)
        .unwrap();
    assert_eq!(record.source_path(), Some(path.to_string_lossy().as_ref()));

    let before = daw.mad().clone();
    let media_before = daw.document().media_store().len();
    assert!(
        daw.mad_import_audio_file(Path::new("/definitely/missing/kss.wav"))
            .is_err()
    );
    assert!(
        daw.mad_import_audio_bytes("broken.wav", b"not an audio file".to_vec(), None)
            .is_err()
    );
    assert_eq!(daw.mad(), &before);
    assert_eq!(daw.document().media_store().len(), media_before);
    assert!(daw.last_error().is_some());

    let _ = std::fs::remove_file(&path);
}

#[test]
fn auto_slice_adds_ranges_in_one_history_step_and_previews() {
    let (_source, bytes) = two_hit_wav();
    let mut daw = new_daw();
    let imported = daw.mad_import_audio_bytes("walk.wav", bytes, None).unwrap();
    let media_id = daw.mad().slice(&imported).unwrap().media_id;

    let peaks: Vec<MadPeak> = daw.mad_source_peaks(media_id, 16).unwrap();
    assert_eq!(peaks.len(), 16);
    assert!(peaks.iter().any(|p| p.abs_max() > 0.3));

    let ranges: Vec<FrameRange> = daw.mad_source_ranges(media_id, -45.0, 100.0).unwrap();
    assert_eq!(ranges.len(), 2);
    assert!(ranges[0].start <= 9_000 && ranges[0].end >= 24_000);
    assert!(ranges[1].start >= 35_000 && ranges[1].start <= 40_000);
    assert_eq!(ranges[1].end, 48_000);

    let ids = daw.mad_auto_slice(-45.0, 100.0).unwrap();
    assert_eq!(ids.len(), 2);
    assert_eq!(daw.mad().slices.len(), 3);
    assert_eq!(daw.mad().slices[1].name, "walk.wav #1");
    assert_eq!(daw.mad().slices[2].name, "walk.wav #2");
    let undo_rows = daw.mad().undo_len();
    assert!(daw.mad().undo_len() > 0);
    // 1 回の Undo で自動追加分だけが消える。
    assert!(daw.mad_undo());
    assert_eq!(daw.mad().slices.len(), 1);
    assert!(daw.mad_undo());
    assert!(daw.mad().slices.is_empty());
    assert_eq!(daw.mad().undo_len(), 0);
    let _ = undo_rows;

    // 全無音・不正パラメータは失敗し、状態・履歴を変更しない。
    let mut silent = AudioBuffer::new(48_000, 1, 4800).unwrap();
    silent.clear();
    let silent_bytes = kss_engine::encode_wav_pcm16(&silent);
    let mut daw = new_daw();
    daw.mad_import_audio_bytes("silent.wav", silent_bytes, None)
        .unwrap();
    let snapshot = daw.mad().clone();
    assert!(daw.mad_auto_slice(-45.0, 100.0).is_err());
    assert_eq!(daw.mad(), &snapshot);
    assert!(daw.mad_auto_slice(0.0, 100.0).is_err());
    assert_eq!(daw.mad(), &snapshot);

    // 引数で指定する完全パラメータ版も使える。
    let params = kss_container_daw::SilenceDetectParams {
        threshold_db: -45.0,
        min_slice_ms: 100.0,
        ..Default::default()
    };
    let direct = daw.auto_slice_mad_media(media_id, params);
    let _ = direct; // この daw には media_id が無いため失敗し状態は不変。
    assert_eq!(daw.mad(), &snapshot);
}

#[test]
fn slice_pad_pattern_bpm_edit_undo_redo_and_delete_restore_references() {
    let bytes = constant_wav(48_000, 4800, 0.25);
    let mut daw = new_daw();
    let s1 = daw
        .mad_import_audio_bytes("one.wav", bytes.clone(), None)
        .unwrap();
    let s2 = daw.mad_import_audio_bytes("two.wav", bytes, None).unwrap();
    assert_eq!(s2, SliceId::new("s2"));

    daw.mad_update_slice(
        &s1,
        MadSliceUpdate {
            pitch: Some(5),
            stretch: Some(1.5),
            reverse: Some(true),
            gain_db: Some(-3.0),
            fade_in: Some(10),
            fade_out: Some(20),
            normalize: Some(true),
            name: Some("renamed.wav".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let updated = daw.mad().slice(&s1).unwrap();
    assert_eq!(updated.pitch, 5);
    assert_eq!(updated.stretch, 1.5);
    assert!(updated.reverse);
    assert_eq!(updated.name, "renamed.wav");

    daw.mad_assign_pad(0, Some(s1.clone())).unwrap();
    daw.mad_select_slice(Some(s1.clone())).unwrap();
    daw.mad_select_step(3).unwrap();
    daw.mad_toggle_step(0, None).unwrap();
    assert!(daw.mad().pattern.steps[0].on);
    assert_eq!(daw.mad().pattern.steps[0].slice.as_ref(), Some(&s1));
    daw.mad_update_step(
        0,
        MadStepUpdate {
            pitch: Some(2),
            velocity: Some(64),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(daw.mad().pattern.steps[0].pitch, 2);
    assert_eq!(daw.mad().pattern.steps[0].velocity, 64);
    daw.mad_set_bpm(140.0).unwrap();
    assert_eq!(daw.mad().pattern.bpm, 140.0);

    // スライス削除は参照を原子的に解除し、1 Undo で参照ごと復元する。
    daw.mad_delete_slice(&s1).unwrap();
    assert!(daw.mad().slice(&s1).is_none());
    assert_eq!(daw.mad().pads[0], None);
    assert_eq!(daw.mad().pattern.steps[0].slice, None);
    assert!(!daw.mad().pattern.steps[0].on);
    assert!(daw.mad_undo());
    assert_eq!(daw.mad().slice(&s1).unwrap().name, "renamed.wav");
    assert_eq!(daw.mad().pads[0], Some(s1.clone()));
    assert_eq!(daw.mad().pattern.steps[0].slice, Some(s1.clone()));
    assert!(daw.mad().pattern.steps[0].on);
    assert!(daw.mad_redo());
    assert!(daw.mad().slice(&s1).is_none());
    assert!(daw.mad_undo());

    // 失敗した編集は状態も履歴も変えない。
    let snapshot = daw.mad().clone();
    let undo_len = daw.mad().undo_len();
    assert!(daw.mad_set_bpm(f64::NAN).is_err());
    assert!(daw.mad_assign_pad(8, Some(s2.clone())).is_err());
    assert!(
        daw.mad_update_slice(
            &s2,
            MadSliceUpdate {
                end: Some(0),
                ..Default::default()
            }
        )
        .is_err()
    );
    assert!(daw.mad_toggle_step(16, None).is_err());
    assert_eq!(daw.mad(), &snapshot);
    assert_eq!(daw.mad().undo_len(), undo_len);

    // Redo は新規編集で破棄される。
    assert!(daw.mad_undo());
    assert!(daw.mad_can_redo());
    daw.mad_set_bpm(150.0).unwrap();
    assert!(!daw.mad_can_redo());
    assert!(!daw.mad_redo());
}

#[test]
fn render_slice_pattern_and_export_wav_are_deterministic_and_atomic() {
    let sr = 48_000;
    let bytes = constant_wav(sr, 4_800, 0.25);
    let mut daw = new_daw();
    let slice = daw.mad_import_audio_bytes("tone.wav", bytes, None).unwrap();
    daw.mad_select_slice(Some(slice.clone())).unwrap();
    daw.mad_toggle_step(0, Some(slice.clone())).unwrap();
    daw.mad_set_step_velocity(0, 127).unwrap();
    daw.mad_set_bpm(120.0).unwrap();

    let rendered = daw.mad_render_slice(&slice).unwrap();
    assert_eq!(rendered.channels(), 2);
    assert_eq!(rendered.sample_rate(), sr);
    assert_eq!(rendered.frames(), 4_800);
    assert!(!rendered.is_silent());
    assert_eq!(rendered, daw.mad_render_slice(&slice).unwrap());

    let pattern = daw.mad_render_pattern(1).unwrap();
    assert_eq!(pattern.channels(), 2);
    assert_eq!(pattern.frames(), 96_000);
    assert!(!pattern.is_silent());
    assert_eq!(pattern, daw.mad_render_pattern(1).unwrap());
    assert!(daw.mad_render_pattern(0).is_err());
    assert!(daw.mad_render_pattern(65).is_err());

    let path = temp_path("export", "wav");
    // 失敗時は既存ファイルを壊さない。
    std::fs::write(&path, b"existing").unwrap();
    assert!(daw.mad_export_wav(0, &path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"existing");

    daw.mad_export_wav(2, &path).unwrap();
    let first = std::fs::read(&path).unwrap();
    assert_eq!(&first[0..4], b"RIFF");
    assert_eq!(&first[8..12], b"WAVE");
    let decoded = decode_wav(&first).unwrap();
    assert_eq!(decoded.sample_rate(), sr);
    assert_eq!(decoded.channels(), 2);
    assert_eq!(decoded.frames(), 96_000 * 2);
    assert!(!decoded.is_silent());
    daw.mad_export_wav(2, &path).unwrap();
    assert_eq!(first, std::fs::read(&path).unwrap());
    assert_eq!(decoded, read_wav_file(&path).unwrap());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn mad_json_roundtrip_and_failed_restore_are_atomic() {
    let bytes = constant_wav(48_000, 2_400, 0.2);
    let mut daw = new_daw();
    let slice = daw.mad_import_audio_bytes("json.wav", bytes, None).unwrap();
    let media_id: MediaId = daw.mad().slice(&slice).unwrap().media_id;
    daw.mad_update_slice(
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
    daw.mad_assign_pad(3, Some(slice.clone())).unwrap();
    daw.mad_toggle_step(0, Some(slice.clone())).unwrap();
    daw.mad_update_step(
        0,
        MadStepUpdate {
            pitch: Some(4),
            velocity: Some(77),
            ..Default::default()
        },
    )
    .unwrap();
    daw.mad_set_bpm(133.0).unwrap();
    daw.select_mad_step(5).unwrap();

    let value = daw.mad_to_json();
    assert_eq!(value["version"], serde_json::json!(1));
    assert_eq!(value["slices"][0]["media_id"], media_id.to_hex());
    assert_eq!(value["pads"][3], slice.0);
    assert_eq!(value["pattern"]["selected_step"], 5);
    let saved_slices = daw.mad().slices.clone();
    let saved_pads = daw.mad().pads.clone();
    let saved_pattern = daw.mad().pattern.clone();

    // 状態を変更してから JSON で復元すると、履歴が空の同一内容へ戻る。
    daw.mad_delete_slice(&slice).unwrap();
    daw.mad_set_bpm(200.0).unwrap();
    assert!(daw.mad().slices.is_empty());
    daw.mad_restore_from_json(&value).unwrap();
    assert_eq!(daw.mad().slices, saved_slices);
    assert_eq!(daw.mad().pads, saved_pads);
    assert_eq!(daw.mad().pattern, saved_pattern);
    assert!(!daw.mad_can_undo());
    assert!(!daw.mad_can_redo());

    // 不正な JSON は現在の状態・履歴を保持し、エラーを残す。
    daw.mad_set_bpm(150.0).unwrap();
    assert!(daw.mad_can_undo());
    let before = daw.mad().clone();
    let mut broken = value.clone();
    broken["version"] = serde_json::json!(2);
    assert!(daw.mad_restore_from_json(&broken).is_err());
    assert_eq!(daw.mad(), &before);
    assert!(daw.last_error().is_some());

    let mut broken = value.clone();
    broken["pattern"]["steps"][0]["velocity"] = serde_json::json!(0);
    assert!(daw.mad_restore_from_json(&broken).is_err());
    assert_eq!(daw.mad(), &before);

    assert!(daw.mad_restore_from_json_str("{not json").is_err());
    assert_eq!(daw.mad(), &before);

    // 欠落/null は空の既定状態として復元する。
    daw.mad_restore_from_json(&serde_json::Value::Null).unwrap();
    assert!(daw.mad().slices.is_empty());
    assert_eq!(daw.mad().pattern.bpm, 120.0);
    assert_eq!(daw.mad().pads, std::array::from_fn(|_| None));
    assert!(!daw.mad_can_undo());
    assert_eq!(daw.mad_to_json()["version"], serde_json::json!(1));
}
