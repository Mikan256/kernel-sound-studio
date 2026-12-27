//! プラグインホストの統合テスト:
//! 状態保存／復元、CLAP 優先・VST3 方針、プロセス隔離クラッシュ復旧、レイテンシと PDC。

use kss_plugin_host::{
    HostConfig, PdcCompensator, PluginError, PluginEvent, PluginEventKind, PluginFormat,
    PluginHost, PluginId, Vst3Policy, builtin_descriptor, select_preferred_plugin,
    total_latency_samples,
};

const WORKER: &str = env!("CARGO_BIN_EXE_kss-plugin-worker");

fn gain_plugin(host: &mut PluginHost) -> PluginId {
    host.load(&builtin_descriptor("mock.clap.gain").expect("builtin descriptor"))
        .expect("load mock clap gain")
}

fn process_constant(host: &mut PluginHost, id: PluginId, value: f32) -> Vec<f32> {
    let mut buf = [value; 16];
    host.process_block(id, &mut buf, 1, 48_000, &[]).unwrap();
    buf.to_vec()
}

#[test]
fn state_save_restore_roundtrip_is_deterministic() {
    let mut host = PluginHost::in_process();
    let id = gain_plugin(&mut host);
    host.set_parameter(id, "gain_db", -6.020_599_913_279_624)
        .unwrap();
    let before = process_constant(&mut host, id, 0.5);
    assert!((before[0] - 0.25).abs() < 1e-4, "gain applied: {before:?}");
    let saved = host.save_state(id).unwrap();
    assert_eq!(saved.len(), 20);
    assert_eq!(&saved[..8], kss_plugin_host::MOCK_STATE_MAGIC);

    // 別インスタンス／別ホストへ状態を復元する。
    let mut restored_host = PluginHost::in_process();
    let restored = restored_host
        .load_with_state(&builtin_descriptor("mock.clap.gain").unwrap(), Some(&saved))
        .unwrap();
    let after = process_constant(&mut restored_host, restored, 0.5);
    assert_eq!(
        before, after,
        "restored plugin must produce identical output"
    );

    // 実行中の状態も復元できる。
    host.set_parameter(id, "gain_db", 0.0).unwrap();
    host.load_state(id, &saved).unwrap();
    let again = process_constant(&mut host, id, 0.5);
    assert_eq!(before, again);

    // 壊れた状態は拒否し、読み込み中インスタンスを壊さない。
    let mut bad = saved.clone();
    bad[0] ^= 0xff;
    assert!(matches!(
        host.load_state(id, &bad),
        Err(PluginError::State(_))
    ));
    assert_eq!(process_constant(&mut host, id, 0.5), before);
}

#[test]
fn clap_is_preferred_and_vst3_follows_policy() {
    let descriptors = kss_plugin_host::builtin_descriptors();
    let chosen = select_preferred_plugin(&descriptors).unwrap();
    assert_eq!(chosen.format, PluginFormat::Clap);
    // VST3 候補だけでも選べる（方針が許せば）。
    let vst3 = builtin_descriptor("mock.vst3.gain").unwrap();
    let only_vst3 = vec![vst3.clone()];
    assert_eq!(
        select_preferred_plugin(&only_vst3).unwrap().format,
        PluginFormat::Vst3
    );

    // T36/ADR-0011 で VST3 は既定で有効。非パス ID の参照モックは従来の
    // in-process モック経路を維持する。
    let mut host = PluginHost::in_process();
    assert_eq!(host.vst3_policy(), &Vst3Policy::Enabled);
    assert!(Vst3Policy::default().allows());
    let id = host.load(&vst3).unwrap();
    let out = process_constant(&mut host, id, 0.5);
    assert_eq!(out[0], 0.5);

    // 明示無効化（Vst3Policy::Disabled）は VST3 を拒否する。
    let mut disabled = PluginHost::in_process_with_config(HostConfig {
        vst3_policy: Vst3Policy::Disabled,
        auto_recover: true,
    });
    let err = disabled.load(&vst3).unwrap_err();
    assert!(matches!(
        err,
        PluginError::UnsupportedFormat {
            format: PluginFormat::Vst3,
            ..
        }
    ));
    assert!(!disabled.vst3_policy().allows());

    // 旧称 EnabledExperimental は後方互換として許可を維持する。
    let mut experimental = PluginHost::in_process_with_config(HostConfig {
        vst3_policy: Vst3Policy::EnabledExperimental,
        auto_recover: true,
    });
    let id = experimental.load(&vst3).unwrap();
    let out = process_constant(&mut experimental, id, 0.5);
    assert_eq!(out[0], 0.5);
}

#[test]
fn worker_process_crash_is_isolated_and_recovers_from_saved_state() {
    let mut host = PluginHost::with_worker_executable(WORKER);
    assert!(host.is_process_isolated());
    let id = gain_plugin(&mut host);
    host.set_parameter(id, "gain_db", -6.020_599_913_279_624)
        .unwrap();
    let saved = host.save_state(id).unwrap();
    let expected = process_constant(&mut host, id, 0.5);
    assert!((expected[0] - 0.25).abs() < 1e-4);

    // 子プロセスを本当に abort させる。
    host.simulate_crash(id).unwrap();
    assert!(host.is_crashed(id));
    assert_eq!(host.recovery_count(id), Some(0));
    assert_eq!(host.last_saved_state(id), Some(saved.as_slice()));

    // ホストは生きており、次の処理で保存状態から自動復旧する。
    let recovered = process_constant(&mut host, id, 0.5);
    assert_eq!(recovered, expected);
    assert!(!host.is_crashed(id));
    assert_eq!(host.recovery_count(id), Some(1));

    // 明示復旧 API と auto_recover 無効時挙動。
    let mut manual = PluginHost::with_worker_and_config(
        WORKER,
        HostConfig {
            vst3_policy: Vst3Policy::default(),
            auto_recover: false,
        },
    );
    let id2 = gain_plugin(&mut manual);
    manual
        .set_parameter(id2, "gain_db", -6.020_599_913_279_624)
        .unwrap();
    let saved2 = manual.save_state(id2).unwrap();
    let before = process_constant(&mut manual, id2, 0.5);
    manual.simulate_crash(id2).unwrap();
    let mut buf = [0.5_f32; 16];
    assert!(matches!(
        manual.process_block(id2, &mut buf, 1, 48_000, &[]),
        Err(PluginError::WorkerCrashed { .. })
    ));
    assert!(manual.recover_plugin(id2).unwrap());
    assert_eq!(manual.last_saved_state(id2), Some(saved2.as_slice()));
    assert_eq!(process_constant(&mut manual, id2, 0.5), before);
    assert_eq!(manual.recovery_count(id2), Some(1));
}

#[test]
fn latency_report_and_pdc_align_parallel_paths() {
    let mut host = PluginHost::with_worker_executable(WORKER);
    let long_desc = builtin_descriptor("mock.clap.delay64").unwrap();
    let short_desc = builtin_descriptor("mock.clap.delay16").unwrap();
    let long = host.load(&long_desc).unwrap();
    let short = host.load(&short_desc).unwrap();

    let report_long = host.latency_report(long).unwrap();
    let report_short = host.latency_report(short).unwrap();
    assert_eq!(report_long.latency_samples, 64);
    assert_eq!(report_short.latency_samples, 16);
    assert_eq!(
        total_latency_samples(&[report_long.latency_samples, report_short.latency_samples]),
        80
    );

    let frames = 128usize;
    let mut impulse = vec![0.0_f32; frames];
    impulse[0] = 1.0;
    let mut long_out = impulse.clone();
    let mut short_out = impulse.clone();
    host.process_block(long, &mut long_out, 1, 48_000, &[])
        .unwrap();
    host.process_block(short, &mut short_out, 1, 48_000, &[])
        .unwrap();
    assert_eq!(long_out[64], 1.0);
    assert_eq!(short_out[16], 1.0);
    assert!(long_out[16].abs() < 1e-9);

    let mut pdc = PdcCompensator::new(
        &[report_long.latency_samples, report_short.latency_samples],
        1,
    )
    .unwrap();
    assert_eq!(pdc.target_latency(), 64);
    assert_eq!(pdc.compensation_for(0), 0);
    assert_eq!(pdc.compensation_for(1), 48);
    let aligned_long = pdc.process_path(0, &long_out).unwrap();
    let aligned_short = pdc.process_path(1, &short_out).unwrap();
    assert_eq!(aligned_long, aligned_short);
    assert_eq!(aligned_long[64], 1.0);
    // 補正後は両パスとも 64 サンプル位置にだけインパルスがある。
    assert_eq!(aligned_long.iter().filter(|&&s| s.abs() > 0.5).count(), 1);

    // ブロック分割しても遅延ラインの出力は一致する。
    let mut pdc_split = PdcCompensator::new(&[64, 16], 1).unwrap();
    let mut acc = Vec::new();
    for chunk in short_out.chunks(7) {
        acc.extend(pdc_split.process_path(1, chunk).unwrap());
    }
    assert_eq!(acc, aligned_short);
}

#[test]
fn mock_plugin_handles_midi_events_and_block_sizes() {
    let mut host = PluginHost::in_process();
    let id = gain_plugin(&mut host);
    let events = [PluginEvent {
        frame: 0,
        kind: PluginEventKind::NoteOn {
            note: 69,
            velocity: 127,
        },
    }];
    let render = |block: usize| -> Vec<f32> {
        let mut host2 = PluginHost::in_process();
        let id2 = gain_plugin(&mut host2);
        let frames = 512usize;
        let mut out = Vec::new();
        let mut pos = 0;
        while pos < frames {
            let n = block.min(frames - pos);
            let mut buf = vec![0.0_f32; n];
            let local_events: Vec<PluginEvent> = events
                .iter()
                .filter(|e| e.frame as usize >= pos && (e.frame as usize) < pos + n)
                .map(|e| PluginEvent {
                    frame: e.frame - pos as u32,
                    kind: e.kind,
                })
                .collect();
            host2
                .process_block(id2, &mut buf, 1, 48_000, &local_events)
                .unwrap();
            out.extend(buf);
            pos += n;
        }
        out
    };
    let a = render(512);
    let b = render(7);
    assert!(a.iter().any(|s| s.abs() > 0.01), "note must be audible");
    assert_eq!(a, b);
    let _ = (host.save_state(id).unwrap(), id);
}
