//! SFZ 再生統合テスト:
//! 未指定・未検出の明示エラー、SMF 生成、実 `sfizz_render` による非無音レンダ。
//! 実 sfizz_render が無い環境では理由を表示してスキップする（環境依存）。

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use kss_engine::error::EngineError;
use kss_engine::sfz::{SfzRenderer, build_smf, validate_sfz_path};
use kss_engine::{
    Engine, MidiEvent, MidiEventKind, encode_wav_pcm16, reference_tone, resolve_sfizz_render,
};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "kss-engine-sfz-{}-{tag}-{nanos}",
        std::process::id()
    ));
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
fn missing_sfz_and_unavailable_renderer_are_explicit_errors() {
    let empty = validate_sfz_path(Path::new("")).unwrap_err();
    assert!(matches!(empty, EngineError::SfzNotSpecified));
    assert!(empty.to_string().contains("SFZ"));

    let missing = validate_sfz_path(Path::new("/definitely/not/here/missing.sfz")).unwrap_err();
    assert!(matches!(missing, EngineError::SfzNotFound(_)));
    assert!(missing.to_string().contains("not found"));

    // 未指定パスをそのまま SfzRenderer へ渡しても同じ明示エラー。
    let err = SfzRenderer::new("").unwrap_err();
    assert!(matches!(err, EngineError::SfzNotSpecified));

    // 実行ファイル不在も明示エラー。
    let dir = temp_dir("unavailable");
    let sfz = write_fixture(&dir);
    let err = SfzRenderer::new_with_executable(&sfz, dir.join("no-such-sfizz-render")).unwrap_err();
    assert!(matches!(err, EngineError::SfzRendererUnavailable(_)));
    assert!(err.to_string().contains("sfizz_render"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn smf_fixture_has_tempo_and_note_events() {
    let events = vec![
        MidiEvent {
            sample: kss_core::SamplePos(0),
            kind: MidiEventKind::NoteOn {
                note: 60,
                velocity: 100,
            },
        },
        MidiEvent {
            sample: kss_core::SamplePos(24_000),
            kind: MidiEventKind::NoteOff { note: 60 },
        },
    ];
    let smf = build_smf(48_000, 20_000, &events);
    assert_eq!(&smf[0..4], b"MThd");
    assert_eq!(&smf[4..8], &6u32.to_be_bytes());
    assert_eq!(&smf[8..10], &[0, 0]); // format 0
    assert_eq!(&smf[10..12], &[0, 1]); // one track
    assert_eq!(&smf[12..14], &960u16.to_be_bytes()); // PPQ
    assert_eq!(&smf[14..18], b"MTrk");
    // 48 kHz では 1 tick = 1 sample なので NoteOff は 24,000 tick。
    assert!(smf.windows(3).any(|w| w == [0x90, 60, 100]));
    assert!(smf.windows(3).any(|w| w == [0x80, 60, 0]));
}

#[test]
fn real_sfizz_render_produces_nonsilent_audio_or_skips_with_reason() {
    if let Err(e) = resolve_sfizz_render() {
        eprintln!("SKIP real_sfizz_render_produces_nonsilent_audio_or_skips_with_reason: {e}");
        return;
    }
    let dir = temp_dir("real");
    let sfz = write_fixture(&dir);
    let renderer = match SfzRenderer::new(&sfz) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("SKIP real sfizz render: {e}");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
    };
    let events = vec![
        MidiEvent {
            sample: kss_core::SamplePos(0),
            kind: MidiEventKind::NoteOn {
                note: 60,
                velocity: 100,
            },
        },
        MidiEvent {
            sample: kss_core::SamplePos(24_000),
            kind: MidiEventKind::NoteOff { note: 60 },
        },
    ];
    let rendered = renderer
        .render_events(48_000, 2, &events, 48_000)
        .expect("sfizz_render should render");
    assert_eq!(rendered.frames(), 48_000);
    assert_eq!(rendered.channels(), 2);
    assert!(!rendered.is_silent(), "sfizz render must be non-silent");
    assert!(rendered.peak() > 0.01, "peak {}", rendered.peak());
    assert!(rendered.rms() > 0.005, "rms {}", rendered.rms());

    // エンジン経由（from_midi_events_with_sfz）でも非無音。
    let engine = Engine::from_midi_events_with_sfz(48_000, 2, events.clone(), &sfz).unwrap();
    assert!(engine.has_sfz_audio());
    let offline = engine.render_offline(48_000).unwrap();
    assert_eq!(offline.frames(), 48_000);
    assert!(!offline.is_silent(), "engine SFZ path must be non-silent");
    assert!(offline.peak() > 0.01);

    // 同じ入力の再レンダは決定的（PCM16 バイト一致）。
    let again = renderer.render_events(48_000, 2, &events, 48_000).unwrap();
    assert_eq!(encode_wav_pcm16(&rendered), encode_wav_pcm16(&again));
    let _ = std::fs::remove_dir_all(&dir);
}
