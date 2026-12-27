//! 実 VST3 プラグイン（`sfizz.vst3`）を外部 C++ ワーカーで隔離ロードする統合テスト。
//!
//! `KSS_VST3_WORKER`（ビルド済み `kss-vst3-worker`）と `KSS_VST3_PLUGIN`
//! （`sfizz.vst3` バンドル）が揃った環境でのみ実行する。無い環境では理由を
//! 表示してスキップし、テスト自体は壊れない。

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use kss_plugin_host::{
    HostConfig, PluginDescriptor, PluginError, PluginEvent, PluginEventKind, PluginFormat,
    PluginHost, PluginId, Vst3Policy,
};

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
}

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "kss-vst3-test-{}-{tag}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn render_note(host: &mut PluginHost, id: PluginId) -> Vec<f32> {
    let frames = 24_000usize;
    let mut samples = vec![0.0f32; frames * 2];
    let events = [
        PluginEvent {
            frame: 0,
            kind: PluginEventKind::NoteOn {
                note: 60,
                velocity: 100,
            },
        },
        PluginEvent {
            frame: 18_000,
            kind: PluginEventKind::NoteOff { note: 60 },
        },
    ];
    host.process_block(id, &mut samples, 2, 48_000, &events)
        .expect("VST3 worker must process audio");
    samples
}

fn peak_rms(samples: &[f32]) -> (f32, f64) {
    let peak = samples.iter().fold(0.0f32, |a, s| a.max(s.abs()));
    let sum_sq: f64 = samples.iter().map(|s| (f64::from(*s)).powi(2)).sum();
    let rms = (sum_sq / samples.len().max(1) as f64).sqrt();
    (peak, rms)
}

#[test]
fn vst3_descriptor_policy_and_missing_resource_errors() {
    let dir = temp_dir("errors");
    let fake_plugin = dir.join("fake.vst3");
    std::fs::create_dir_all(&fake_plugin).unwrap();

    // パス→ディスクリプタのヘルパ。
    let descriptor = PluginDescriptor::vst3_bundle(&fake_plugin, "Fake").unwrap();
    assert_eq!(descriptor.format, PluginFormat::Vst3);
    assert_eq!(descriptor.name, "Fake");
    assert!(PathBuf::from(&descriptor.id).is_absolute());

    // 存在しないパスはヘルパでも PluginUnavailable。
    let missing = dir.join("missing.vst3");
    let err = PluginDescriptor::vst3_bundle(&missing, "Missing").unwrap_err();
    assert!(matches!(
        err,
        PluginError::PluginUnavailable { ref path, .. } if path == &missing
    ));

    // 明示無効化（Vst3Policy::Disabled）は UnsupportedFormat。
    let mut disabled = PluginHost::in_process_with_config(HostConfig {
        vst3_policy: Vst3Policy::Disabled,
        auto_recover: true,
    });
    let err = disabled.load(&descriptor).unwrap_err();
    assert!(matches!(
        err,
        PluginError::UnsupportedFormat {
            format: PluginFormat::Vst3,
            ..
        }
    ));

    // VST3 ワーカー不在は、KSS_VST3_WORKER を案内する WorkerLaunch。
    let mut no_worker = PluginHost::in_process_with_config(HostConfig {
        vst3_policy: Vst3Policy::Enabled,
        auto_recover: true,
    });
    let err = no_worker.load(&descriptor).unwrap_err();
    assert!(matches!(err, PluginError::WorkerLaunch { .. }), "{err}");
    assert!(
        err.to_string().contains("KSS_VST3_WORKER"),
        "worker error must mention KSS_VST3_WORKER: {err}"
    );

    // バンドルパス不在は PluginUnavailable（ワーカー有無に関わらず）。
    let missing_desc = PluginDescriptor::new(
        missing.to_string_lossy().into_owned(),
        "Missing",
        PluginFormat::Vst3,
        0,
    );
    let err = no_worker.load(&missing_desc).unwrap_err();
    assert!(
        matches!(err, PluginError::PluginUnavailable { .. }),
        "{err}"
    );

    // 非パス ID の参照モック（mock.vst3.gain）は従来のモック経路を維持する。
    let mock = PluginHost::in_process()
        .load(&kss_plugin_host::builtin_descriptor("mock.vst3.gain").unwrap());
    assert!(mock.is_ok(), "mock VST3 path must keep working: {mock:?}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn real_sfizz_vst3_worker_end_to_end_or_skips_with_reason() {
    let worker = match env_path("KSS_VST3_WORKER") {
        Some(p) if p.is_file() => p,
        Some(p) => {
            eprintln!(
                "SKIP real_sfizz_vst3_worker_end_to_end: KSS_VST3_WORKER points to non-file {}",
                p.display()
            );
            return;
        }
        None => {
            eprintln!(
                "SKIP real_sfizz_vst3_worker_end_to_end: KSS_VST3_WORKER is not set \
                 (build native/vst3-worker/build.sh and point KSS_VST3_WORKER at kss-vst3-worker)"
            );
            return;
        }
    };
    let plugin = match env_path("KSS_VST3_PLUGIN") {
        Some(p) if p.exists() => p,
        Some(p) => {
            eprintln!(
                "SKIP real_sfizz_vst3_worker_end_to_end: KSS_VST3_PLUGIN not found at {}",
                p.display()
            );
            return;
        }
        None => {
            eprintln!(
                "SKIP real_sfizz_vst3_worker_end_to_end: KSS_VST3_PLUGIN is not set \
                 (expected path to sfizz.vst3 bundle)"
            );
            return;
        }
    };

    let descriptor = PluginDescriptor::vst3_bundle(&plugin, "sfizz").unwrap();
    assert_eq!(descriptor.format, PluginFormat::Vst3);

    let mut host = PluginHost::with_vst3_worker_and_config(
        &worker,
        HostConfig {
            vst3_policy: Vst3Policy::Enabled,
            auto_recover: true,
        },
    );
    assert!(host.is_process_isolated());
    assert_eq!(host.vst3_worker_executable(), Some(worker.as_path()));

    let id = host.load(&descriptor).expect("real sfizz.vst3 must load");
    let base = render_note(&mut host, id);
    let (peak, rms) = peak_rms(&base);
    assert!(
        peak > 0.01,
        "sfizz.vst3 NoteOn must be non-silent (peak={peak})"
    );
    assert!(rms > 0.001, "sfizz.vst3 rms too low ({rms})");
    assert!(base.iter().any(|s| s.abs() > 0.01));

    // レイテンシ報告（sfizz は 0 を報告するが API 経由で取得できること）。
    let latency = host.latency_samples(id).unwrap();
    let report = host.latency_report(id).unwrap();
    assert_eq!(report.plugin, id);
    assert_eq!(report.latency_samples, latency);
    eprintln!("real sfizz.vst3: latency_samples={latency} peak={peak:.6} rms={rms:.6}");

    // 状態保存 → 別ホストで復元。
    let saved = host.save_state(id).unwrap();
    assert!(
        saved.starts_with(b"KSSVST3\0"),
        "state must use KSSVST3 wrapper"
    );
    let saved2 = host.save_state(id).unwrap();

    let mut restored_host = PluginHost::with_vst3_worker_and_config(
        &worker,
        HostConfig {
            vst3_policy: Vst3Policy::Enabled,
            auto_recover: true,
        },
    );
    let restored = restored_host
        .load_with_state(&descriptor, Some(&saved))
        .expect("saved sfizz.vst3 state must restore");
    let restored_out = render_note(&mut restored_host, restored);
    let (r_peak, r_rms) = peak_rms(&restored_out);
    assert!(
        r_peak > 0.01,
        "restored state must be non-silent (peak={r_peak})"
    );
    eprintln!(
        "state save/restore: bytes={} deterministic={} restored_peak={r_peak:.6} restored_rms={r_rms:.6}",
        saved.len(),
        saved == saved2
    );

    // 壊れた状態は State エラーを返し、インスタンスは生き続ける。
    let err = restored_host
        .load_state(restored, b"not a valid vst3 state")
        .unwrap_err();
    assert!(matches!(err, PluginError::State(_)), "{err}");
    let after_bad = render_note(&mut restored_host, restored);
    let (ab_peak, _) = peak_rms(&after_bad);
    assert!(
        ab_peak > 0.01,
        "plugin must stay usable after bad state (peak={ab_peak})"
    );

    // クラッシュ隔離 → 自動復旧 → 復旧回数。
    host.simulate_crash(id).unwrap();
    assert!(host.is_crashed(id));
    assert_eq!(host.recovery_count(id), Some(0));
    assert_eq!(host.last_saved_state(id), Some(saved.as_slice()));
    let recovered = render_note(&mut host, id);
    assert!(!host.is_crashed(id));
    assert_eq!(host.recovery_count(id), Some(1));
    let (c_peak, c_rms) = peak_rms(&recovered);
    assert!(
        c_peak > 0.01,
        "recovered render must be non-silent (peak={c_peak})"
    );
    eprintln!("crash isolation: recovered=true recovery_count=1 peak={c_peak:.6} rms={c_rms:.6}");

    // パラメータ設定（有効 ID / 不正キー / 範囲外）。
    host.set_parameter(id, "0", 0.5)
        .expect("numeric VST3 parameter id should be accepted");
    let err = host
        .set_parameter(id, "no_such_parameter", 0.5)
        .unwrap_err();
    assert!(matches!(err, PluginError::InvalidInput(_)), "{err}");
    let err = host.set_parameter(id, "0", 2.0).unwrap_err();
    assert!(matches!(err, PluginError::InvalidInput(_)), "{err}");
    let after_param = render_note(&mut host, id);
    let (p_peak, _) = peak_rms(&after_param);
    assert!(
        p_peak > 0.001,
        "plugin must still render after parameter change"
    );

    // 明示無効化では実 VST3 バンドルをロードできない。
    let mut disabled = PluginHost::with_vst3_worker_and_config(
        &worker,
        HostConfig {
            vst3_policy: Vst3Policy::Disabled,
            auto_recover: true,
        },
    );
    let err = disabled.load(&descriptor).unwrap_err();
    assert!(
        matches!(err, PluginError::UnsupportedFormat { .. }),
        "{err}"
    );
}
