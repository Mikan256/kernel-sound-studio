//! 実ファイル WAV 入出力（読込→トリム/フェード→書出→再読込）と
//! 失敗時の状態保持の統合テスト。

use std::path::PathBuf;

use kss_audio_editor::AudioEditorState;
use kss_engine::{AudioBuffer, decode_wav, encode_wav_pcm16};

fn unique_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("kss-audio-fileio-{}-{tag}", std::process::id()))
}

fn constant_buffer(frames: usize, value: f32) -> AudioBuffer {
    let mut buffer = AudioBuffer::new(48_000, 2, frames).unwrap();
    for s in buffer.samples_mut() {
        *s = value;
    }
    buffer
}

#[test]
fn wav_file_trim_fade_export_reload_roundtrip() {
    let src_path = unique_path("src.wav");
    let out_path = unique_path("out.wav");
    let _ = std::fs::remove_file(&src_path);
    let _ = std::fs::remove_file(&out_path);

    let source = constant_buffer(4_800, 0.5);
    std::fs::write(&src_path, encode_wav_pcm16(&source)).unwrap();

    let mut state = AudioEditorState::new();
    state.load_wav_file(&src_path).unwrap();
    let params = state.selected_region_params().unwrap();
    assert_eq!(params.length_samples, 4_800);

    // トリム（4800 中の 1200..3600）→ フェード（両端 600）。
    state.apply_trim(1_200, 2_400).unwrap();
    state.set_fades(600, 600).unwrap();
    let params = state.selected_region_params().unwrap();
    assert_eq!(
        (
            params.offset_samples,
            params.length_samples,
            params.fade_in_samples,
            params.fade_out_samples
        ),
        (1_200, 2_400, 600, 600)
    );

    state.export_wav_file(&out_path).unwrap();
    let exported = decode_wav(&std::fs::read(&out_path).unwrap()).unwrap();
    assert_eq!(exported.sample_rate(), 48_000);
    assert_eq!(exported.channels(), 2);
    assert_eq!(exported.frames(), 2_400);
    // フェード端は 0、中央は元の 0.5（PCM16 量化誤差の範囲内）。
    assert!(
        exported.samples()[0].abs() < 0.01,
        "{}",
        exported.samples()[0]
    );
    let mid = 1_200 * 2;
    assert!(
        (exported.samples()[mid] - 0.5).abs() < 0.001,
        "mid={}",
        exported.samples()[mid]
    );
    let last = exported.samples().len() - 1;
    assert!(
        exported.samples()[last].abs() < 0.01,
        "{}",
        exported.samples()[last]
    );

    // 書き出したファイルを新しい状態へ再読込できる。
    let mut reloaded = AudioEditorState::new();
    reloaded.load_wav_file(&out_path).unwrap();
    assert_eq!(
        reloaded.selected_region_params().unwrap().length_samples,
        2_400
    );

    let _ = std::fs::remove_file(&src_path);
    let _ = std::fs::remove_file(&out_path);
}

#[test]
fn failed_file_load_and_export_keep_current_state() {
    let mut state = AudioEditorState::with_demo_tone().unwrap();
    let before = state.selected_region_params().unwrap();

    let missing = unique_path("definitely-missing.wav");
    let err = state.load_wav_file(&missing).unwrap_err();
    assert!(err.contains("definitely-missing"), "{err}");
    assert_eq!(state.selected_region_params(), Some(before));
    assert!(state.last_error().is_some());

    // WAV でないファイルを渡しても現在の状態は不変。
    let garbage = unique_path("garbage.wav");
    std::fs::write(&garbage, b"this is not a wav file").unwrap();
    assert!(state.load_wav_file(&garbage).is_err());
    assert_eq!(state.selected_region_params(), Some(before));
    let _ = std::fs::remove_file(&garbage);

    // 書き出し先ディレクトリが無ければ失敗し、状態は不変。
    let bad_out = std::env::temp_dir()
        .join("kss-no-such-dir-xyz")
        .join("out.wav");
    assert!(state.export_wav_file(&bad_out).is_err());
    assert_eq!(state.selected_region_params(), Some(before));
}
