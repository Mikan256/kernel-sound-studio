//! kss-cli T4 ゴールデン WAV テストと CLI レンダ検証。

use std::path::PathBuf;
use std::process::Command;

use kss_core::hash::{sha256, to_hex};
use kss_engine::{ProcessParams, decode_wav, encode_wav_pcm16, reference_tone, render_processed};

const GOLDEN_WAV: &[u8] = include_bytes!("fixtures/golden.wav");

fn temp_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("kss-cli-test-{}-{tag}.wav", std::process::id()))
}

fn run_cli(args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_kss-cli"))
        .args(args)
        .output()
        .expect("run kss-cli");
    assert!(
        output.status.success(),
        "kss-cli failed: {:?}\nstdout: {}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stat_f64(stdout: &str, key: &str) -> f64 {
    let prefix = format!("{key}=");
    stdout
        .split_whitespace()
        .find_map(|tok| tok.strip_prefix(&prefix))
        .unwrap_or_else(|| panic!("missing {key} in output: {stdout}"))
        .parse()
        .unwrap_or_else(|e| panic!("bad {key} value: {e}"))
}

#[test]
fn golden_wav_matches_deterministic_render() {
    let args = [
        "render",
        "--duration",
        "4800",
        "--sample-rate",
        "48000",
        "--channels",
        "1",
        "--frequency",
        "440",
        "--trim-start",
        "120",
        "--trim-length",
        "2400",
        "--fade-in",
        "240",
        "--fade-out",
        "480",
        "--gain-db",
        "-6",
    ];
    let out_a = temp_path("golden-a");
    let out_b = temp_path("golden-b");
    let mut args_a: Vec<&str> = args.to_vec();
    args_a.extend(["--output", out_a.to_str().unwrap()]);
    let stdout = run_cli(&args_a);
    let mut args_b: Vec<&str> = args.to_vec();
    args_b.extend(["--output", out_b.to_str().unwrap()]);
    run_cli(&args_b);

    let bytes_a = std::fs::read(&out_a).unwrap();
    let bytes_b = std::fs::read(&out_b).unwrap();
    assert_eq!(bytes_a, GOLDEN_WAV, "golden WAV byte mismatch");
    assert_eq!(bytes_a, bytes_b, "render is deterministic");
    assert_eq!(
        stdout.split_whitespace().find(|t| t.starts_with("frames=")),
        Some("frames=2400")
    );
    assert_eq!(
        stdout
            .split_whitespace()
            .find(|t| t.starts_with("sample_rate=")),
        Some("sample_rate=48000")
    );
    assert_eq!(
        stdout
            .split_whitespace()
            .find(|t| t.starts_with("channels=")),
        Some("channels=1")
    );
    assert_eq!(stat_f64(&stdout, "bytes"), GOLDEN_WAV.len() as f64);
    let reported_rms = stat_f64(&stdout, "rms");
    assert!(reported_rms > 0.05, "rms {reported_rms}");
    let reported_sha = stdout
        .split_whitespace()
        .find_map(|t| t.strip_prefix("sha256="))
        .unwrap();
    assert_eq!(reported_sha, to_hex(&sha256(GOLDEN_WAV)));

    // ゴールデン WAV の長さ・RMS を独立に確認。
    let decoded = decode_wav(GOLDEN_WAV).unwrap();
    assert_eq!(decoded.frames(), 2400);
    assert_eq!(decoded.sample_rate(), 48_000);
    assert_eq!(decoded.channels(), 1);
    assert_eq!(decoded.samples().len(), 2400);
    assert!(
        (decoded.rms() - reported_rms).abs() < 1e-4,
        "reported rms {} vs decoded {}",
        reported_rms,
        decoded.rms()
    );
    assert!(decoded.rms() > 0.05);
    assert!(decoded.peak() <= 0.25);

    let _ = std::fs::remove_file(out_a);
    let _ = std::fs::remove_file(out_b);
}

#[test]
fn render_default_command_is_non_silent() {
    let out = temp_path("default");
    let stdout = run_cli(&["render", "--output", out.to_str().unwrap()]);
    let bytes = std::fs::read(&out).unwrap();
    let decoded = decode_wav(&bytes).unwrap();
    assert_eq!(decoded.sample_rate(), 48_000);
    assert_eq!(decoded.channels(), 2);
    assert_eq!(decoded.frames(), 48_000);
    assert!(decoded.rms() > 0.1, "default tone must be non-silent");
    assert_eq!(
        stdout.split_whitespace().find(|t| t.starts_with("frames=")),
        Some("frames=48000")
    );
    assert!(stat_f64(&stdout, "rms") > 0.1);
    // 2 回実行しても同一バイト列。
    let out2 = temp_path("default-2");
    run_cli(&["render", "--output", out2.to_str().unwrap()]);
    assert_eq!(bytes, std::fs::read(&out2).unwrap());
    let _ = std::fs::remove_file(out);
    let _ = std::fs::remove_file(out2);
}

#[test]
fn render_wav_input_applies_trim_fade_gain() {
    let input = temp_path("input");
    let source = reference_tone(48_000, 2, 1200, 440.0).unwrap();
    std::fs::write(&input, encode_wav_pcm16(&source)).unwrap();
    let out = temp_path("trimmed");
    let stdout = run_cli(&[
        "render",
        "--input",
        input.to_str().unwrap(),
        "--output",
        out.to_str().unwrap(),
        "--trim-start",
        "100",
        "--trim-length",
        "500",
        "--fade-in",
        "50",
        "--fade-out",
        "50",
        "--gain-db",
        "3",
    ]);
    let params = ProcessParams {
        offset_frames: 100,
        length_frames: Some(500),
        fade_in_frames: 50,
        fade_out_frames: 50,
        gain_db: 3.0,
    };
    // CLI は入力 WAV を PCM16 で読み込むため、同じデコード後のバッファから期待値を作る。
    let decoded_input = decode_wav(&encode_wav_pcm16(&source)).unwrap();
    let expected = render_processed(&decoded_input, &params).unwrap();
    let actual_bytes = std::fs::read(&out).unwrap();
    assert_eq!(actual_bytes, encode_wav_pcm16(&expected));
    let decoded = decode_wav(&actual_bytes).unwrap();
    assert_eq!(decoded.frames(), 500);
    assert_eq!(decoded.channels(), 2);
    assert!(decoded.rms() > 0.1);
    assert_eq!(
        stdout.split_whitespace().find(|t| t.starts_with("frames=")),
        Some("frames=500")
    );
    let _ = std::fs::remove_file(input);
    let _ = std::fs::remove_file(out);
}
