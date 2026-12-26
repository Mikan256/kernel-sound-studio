//! 実 `sfizz.clap` × 外部 C++ CLAP ワーカー統合テスト（T19 / ADR-0009）。
//!
//! `KSS_SFIZZ_CLAP` と `KSS_CLAP_WORKER`（または隣接配置）が揃った環境で
//! 非無音レンダ・状態保存→復元・異常系を検証する。依存が無い環境では
//! 理由を表示してスキップし、テスト自体は壊れない。

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use kss_engine::error::EngineError;
use kss_engine::sfz::{
    SfzBackend, SfzClapRenderer, render_sfz_offline_ex, resolve_clap_worker, resolve_sfizz_clap,
};
use kss_engine::{MidiEvent, MidiEventKind, encode_wav_pcm16, reference_tone};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "kss-engine-clap-{tag}-{}-{nanos}",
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

fn note_events() -> Vec<MidiEvent> {
    vec![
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
    ]
}

#[test]
fn clap_missing_paths_are_explicit_errors() {
    let dir = temp_dir("missing");
    let sfz = write_fixture(&dir);
    let err =
        SfzClapRenderer::new_with_paths(&sfz, dir.join("no.sfizz.clap"), dir.join("no-worker"))
            .unwrap_err();
    assert!(matches!(err, EngineError::SfzRendererUnavailable(_)));
    assert!(err.to_string().contains("KSS_SFIZZ_CLAP"), "{err}");

    // ワーカーが異常終了してもホストは巻き込まれず明示エラーになる（/bin/false 代替）。
    // ダミーの .clap ファイルで足りる（異常終了するワーカーはプラグインを
    // ロードしない）ため、実 sfizz.clap が無い環境でも決定的に検証できる。
    let dummy_clap = dir.join("dummy.clap");
    std::fs::write(&dummy_clap, b"not a real plugin").unwrap();
    let false_bin = PathBuf::from("/bin/false");
    if false_bin.is_file() {
        let renderer = SfzClapRenderer::new_with_paths(&sfz, &dummy_clap, &false_bin).unwrap();
        let err = renderer
            .render_events(48_000, 2, &note_events(), 48_000)
            .unwrap_err();
        assert!(matches!(err, EngineError::SfzRenderFailed(_)), "{err}");
        // クラッシュ後もホスト（このプロセス）は生きており、同じ検証が繰り返せる。
        let err2 = renderer
            .render_events(48_000, 2, &note_events(), 48_000)
            .unwrap_err();
        assert!(matches!(err2, EngineError::SfzRenderFailed(_)), "{err2}");
    }
    // 空 SFZ・存在しない SFZ は従来と同じ明示エラー。
    assert!(matches!(
        SfzClapRenderer::new("").unwrap_err(),
        EngineError::SfzNotSpecified
    ));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn real_sfizz_clap_worker_renders_and_restores_state_or_skips() {
    // T25: CLAP 環境変数が明示された検証実行では、解決できないことを
    // スキップで握り潰さない（実機検証が無言で素通りするのを防ぐ）。
    let clap_env_explicit = std::env::var_os("KSS_SFIZZ_CLAP").is_some()
        || std::env::var_os("KSS_CLAP_WORKER").is_some();
    let (clap, worker) = match (resolve_sfizz_clap(), resolve_clap_worker()) {
        (Ok(c), Ok(w)) => (c, w),
        (Err(e), _) if clap_env_explicit => {
            panic!("KSS_SFIZZ_CLAP/KSS_CLAP_WORKER explicitly set but sfizz.clap unavailable: {e}")
        }
        (Err(e), _) => {
            eprintln!("SKIP real_sfizz_clap_worker: sfizz.clap unavailable: {e}");
            return;
        }
        (_, Err(e)) if clap_env_explicit => {
            panic!("KSS_SFIZZ_CLAP/KSS_CLAP_WORKER explicitly set but worker unavailable: {e}")
        }
        (_, Err(e)) => {
            eprintln!("SKIP real_sfizz_clap_worker: clap worker unavailable: {e}");
            return;
        }
    };
    let dir = temp_dir("real");
    let sfz = write_fixture(&dir);
    let renderer = SfzClapRenderer::new_with_paths(&sfz, &clap, &worker).unwrap();

    let (rendered, info) = renderer
        .render_events(48_000, 2, &note_events(), 48_000)
        .expect("CLAP worker should render");
    assert_eq!(rendered.frames(), 48_000);
    assert!(!rendered.is_silent(), "CLAP render must be non-silent");
    assert!(rendered.peak() > 0.01, "peak {}", rendered.peak());
    let state = info.state.clone().expect("CLAP worker should save state");
    assert!(!state.is_empty());
    eprintln!(
        "real sfizz.clap: latency_samples={} state_bytes={} peak={:.6}",
        info.latency_samples,
        state.len(),
        rendered.peak()
    );

    // 保存状態で復元レンダしても非無音（状態往復）。
    let (restored, _) = renderer
        .render_events_with_state(48_000, 2, &note_events(), 48_000, Some(&state))
        .expect("CLAP worker should render from saved state");
    assert!(
        !restored.is_silent(),
        "restored-state render must be non-silent"
    );
    // T25: 保存状態からの復元レンダは初回レンダと一致する（状態往復の確定）。
    assert_eq!(
        rendered.samples(),
        restored.samples(),
        "restored-state render must match the original render"
    );

    // 統一経路では CLAP バックエンドが選ばれる。
    let outcome = render_sfz_offline_ex(&sfz, 48_000, 2, &note_events(), 48_000).unwrap();
    assert!(
        matches!(outcome.backend, SfzBackend::Clap { .. }),
        "expected CLAP backend, got {:?}",
        outcome.backend
    );
    assert!(outcome.state.is_some());

    // 不正 SFZ（存在しないサンプル）はエラーか無音のいずれかで、ホストは生き続ける。
    let bad_sfz = dir.join("bad.sfz");
    std::fs::write(&bad_sfz, "<region> sample=missing.wav lokey=60 hikey=60\n").unwrap();
    let bad = SfzClapRenderer::new_with_paths(&bad_sfz, &clap, &worker).unwrap();
    match bad.render_events(48_000, 2, &note_events(), 12_000) {
        Ok((buf, _)) => assert!(buf.is_silent(), "missing sample must not produce sound"),
        Err(e) => eprintln!("bad SFZ correctly errored: {e}"),
    }
    // 悪い SFZ の後でも正常レンダできる（隔離確認）。
    let (again, _) = renderer
        .render_events(48_000, 2, &note_events(), 12_000)
        .expect("host must survive bad SFZ");
    assert_eq!(again.frames(), 12_000);

    let _ = std::fs::remove_dir_all(&dir);
}

/// T25: 実 C++ ワーカーの abort（`KSS_CLAP_WORKER_CRASH=1`）がホストを巻き込まず
/// 明示エラーになり、連続して呼び出してもホストが生存していることを確認する。
/// プラグインロード前に abort するため、実 sfizz.clap が無い環境でもワーカーだけで検証できる。
#[cfg(unix)]
#[test]
fn real_clap_worker_abort_is_isolated_and_host_survives() {
    use std::os::unix::fs::PermissionsExt;

    let worker_explicit = std::env::var_os("KSS_CLAP_WORKER").is_some();
    let worker = match resolve_clap_worker() {
        Ok(w) => w,
        Err(e) if worker_explicit => {
            panic!("KSS_CLAP_WORKER explicitly set but kss-clap-worker unavailable: {e}")
        }
        Err(e) => {
            eprintln!("SKIP real_clap_worker_abort: {e}");
            return;
        }
    };
    let dir = temp_dir("abort");
    let sfz = write_fixture(&dir);
    let dummy_clap = dir.join("dummy.clap");
    std::fs::write(&dummy_clap, b"not a real plugin").unwrap();
    let wrapper = dir.join("crash-worker.sh");
    let escaped = worker.display().to_string().replace('\'', "'\\''");
    std::fs::write(
        &wrapper,
        format!("#!/bin/sh\nKSS_CLAP_WORKER_CRASH=1 exec '{escaped}' \"$@\"\n"),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();

    let renderer = SfzClapRenderer::new_with_paths(&sfz, &dummy_clap, &wrapper).unwrap();
    let err = renderer
        .render_events(48_000, 2, &note_events(), 48_000)
        .unwrap_err();
    assert!(matches!(err, EngineError::SfzRenderFailed(_)), "{err}");
    assert!(err.to_string().contains("kss-clap-worker exited"), "{err}");
    // abort 後もホスト（このプロセス）は生存し、同じレンダラを再実行できる。
    let err2 = renderer
        .render_events(48_000, 2, &note_events(), 48_000)
        .unwrap_err();
    assert!(matches!(err2, EngineError::SfzRenderFailed(_)), "{err2}");
    let _ = std::fs::remove_dir_all(&dir);
}
