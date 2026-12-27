//! 実 VST3 プラグイン（`sfizz.vst3`）を外部 C++ ワーカーで隔離ロードする統合テスト。
//!
//! `KSS_VST3_WORKER`（ビルド済み `kss-vst3-worker`）と `KSS_VST3_PLUGIN`
//! （`sfizz.vst3` バンドル）が揃った環境でのみ実行する。無い環境では理由を
//! 表示してスキップし、テスト自体は壊れない。

use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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
    let mut mock_host = PluginHost::in_process();
    let mock_id = mock_host
        .load(&kss_plugin_host::builtin_descriptor("mock.vst3.gain").unwrap())
        .expect("mock VST3 path must keep working");
    // 参照モックでは VST3 イントロスペクションは明示エラー。
    let err = mock_host.list_parameters(mock_id).unwrap_err();
    assert!(matches!(err, PluginError::InvalidInput(_)), "{err}");
    // 参照モックではエディタも明示エラー（EditorUnavailable）。
    let err = mock_host.open_editor(mock_id).unwrap_err();
    assert!(matches!(err, PluginError::EditorUnavailable(_)), "{err}");
    let err = mock_host.close_editor(mock_id).unwrap_err();
    assert!(matches!(err, PluginError::EditorUnavailable(_)), "{err}");

    let _ = std::fs::remove_dir_all(&dir);
}

fn bwrap_available() -> bool {
    ["/usr/bin/bwrap", "/bin/bwrap"]
        .iter()
        .any(|p| std::path::Path::new(p).is_file())
        || std::process::Command::new("bwrap")
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
}

/// sforzando は `/opt/Plogue/Aria/libAria.so` を要求するため、bwrap で
/// `/opt` を `/tmp/opencode/sforzando-root/opt` に差し替えて起動する薄い
/// ワーカーラッパーを作る。
fn write_bwrap_worker(worker: &std::path::Path, dir: &std::path::Path) -> PathBuf {
    let script = dir.join("kss-vst3-worker-bwrap.sh");
    let content = format!(
        "#!/bin/sh\nexec bwrap --ro-bind / / --dev-bind /dev /dev --bind /tmp /tmp \
         --bind /tmp/opencode/sforzando-root/opt /opt --proc /proc --unshare-pid \
         --die-with-parent --setenv HOME /tmp/opencode/sforzando-home '{}'\n",
        worker.display()
    );
    std::fs::write(&script, content).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();
    }
    script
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

    // 出力バス／スピーカー構成レポート。
    let buses = host.list_buses(id).expect("list_buses");
    assert!(!buses.outputs.is_empty(), "sfizz must report output buses");
    assert!(
        buses.inputs.is_empty(),
        "sfizz is an instrument (no audio inputs)"
    );
    let out0 = &buses.outputs[0];
    assert_eq!(out0.channels, 2);
    assert_eq!(
        out0.speaker_arrangement & 0x3,
        0x3,
        "stereo speaker arrangement"
    );
    assert!(out0.is_main());
    assert!(out0.is_default_active());
    eprintln!(
        "buses: inputs={} outputs={} out0(name={}, channels={}, arrangement=0x{:x}, multi={})",
        buses.inputs.len(),
        buses.outputs.len(),
        out0.name,
        out0.channels,
        out0.speaker_arrangement,
        buses.is_multi_output()
    );

    // パラメータ列挙（sfizz は 2600 超）。
    let params = host.list_parameters(id).expect("list_parameters");
    assert!(
        params.len() >= 2000,
        "unexpected sfizz param count {}",
        params.len()
    );
    let volume = params.iter().find(|p| p.id == 0).expect("param id 0");
    assert_eq!(volume.title, "Volume");
    assert!(volume.can_automate());
    assert!((volume.default_normalized - volume.current_normalized).abs() < 1e-6);
    let bypass_param = params
        .iter()
        .find(|p| p.is_bypass())
        .expect("sfizz should expose a bypass parameter");
    let program_params: Vec<_> = params.iter().filter(|p| p.is_program_change()).collect();
    assert!(
        !program_params.is_empty(),
        "sfizz should expose program change parameters"
    );
    let text = host.parameter_string(id, 0).expect("parameter_string id 0");
    assert!(!text.is_empty(), "parameter string must not be empty");
    assert!(
        host.parameter_string(id, u32::MAX).is_err(),
        "unknown param string must error"
    );
    eprintln!(
        "params: count={} id0(title={}, display={:?}) bypass_id={} program_change_params={}",
        params.len(),
        volume.title,
        text,
        bypass_param.id,
        program_params.len()
    );

    // プログラム／ユニット列挙（sfizz は 16 MIDI チャンネル分のリストを持つ）。
    let programs = host.list_programs(id).expect("list_programs");
    assert!(!programs.units.is_empty(), "sfizz should report units");
    assert!(
        !programs.lists.is_empty(),
        "sfizz should report program lists"
    );
    let first_list = &programs.lists[0];
    assert!(
        first_list.programs.len() >= 128,
        "unexpected program count {}",
        first_list.programs.len()
    );
    let first_program_name = first_list.programs[0].name.clone();
    assert!(!first_program_name.is_empty());
    eprintln!(
        "programs: units={} lists={} first_list(id={}, name={}, programs={}, program0={})",
        programs.units.len(),
        programs.lists.len(),
        first_list.id,
        first_list.name,
        first_list.programs.len(),
        first_program_name
    );

    // プログラム選択（program change パラメータ経由）と範囲外エラー。
    host.select_program(id, first_list.id, 1)
        .expect("select program 1");
    let after_select = host
        .list_parameters(id)
        .expect("list_parameters after select");
    let pc_param = after_select
        .iter()
        .find(|p| p.id == first_list.id as u32)
        .or_else(|| after_select.iter().find(|p| p.is_program_change()))
        .expect("program change param");
    assert!(
        pc_param.current_normalized > 0.0,
        "program select should update normalized value (got {})",
        pc_param.current_normalized
    );
    host.select_program(id, first_list.id, 0)
        .expect("select program 0");
    let err = host.select_program(id, first_list.id, 999_999).unwrap_err();
    assert!(matches!(err, PluginError::InvalidInput(_)), "{err}");
    let err = host.select_program(id, -12345, 0).unwrap_err();
    assert!(matches!(err, PluginError::InvalidInput(_)), "{err}");

    // バイパス（sfizz の bypass パラメータを設定し、列挙値へ反映されること）。
    host.set_bypass(id, true).expect("bypass on");
    let after_bypass = host.list_parameters(id).expect("list after bypass on");
    let bp = after_bypass
        .iter()
        .find(|p| p.is_bypass())
        .expect("bypass param");
    assert!(
        (bp.current_normalized - 1.0).abs() < 1e-6,
        "bypass on normalized={}",
        bp.current_normalized
    );
    host.set_bypass(id, false).expect("bypass off");
    let after_bypass_off = host.list_parameters(id).expect("list after bypass off");
    let bp_off = after_bypass_off
        .iter()
        .find(|p| p.is_bypass())
        .expect("bypass param");
    assert!(
        bp_off.current_normalized.abs() < 1e-6,
        "bypass off normalized={}",
        bp_off.current_normalized
    );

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

#[test]
fn real_sforzando_vst3_introspection_or_skips_with_reason() {
    let worker = match env_path("KSS_VST3_WORKER") {
        Some(p) if p.is_file() => p,
        _ => {
            eprintln!(
                "SKIP real_sforzando_vst3_introspection: KSS_VST3_WORKER is not set or not a file"
            );
            return;
        }
    };
    let plugin = match env_path("KSS_SFORZANDO_VST3") {
        Some(p) if p.exists() => p,
        Some(p) => {
            eprintln!(
                "SKIP real_sforzando_vst3_introspection: KSS_SFORZANDO_VST3 not found at {}",
                p.display()
            );
            return;
        }
        None => {
            eprintln!(
                "SKIP real_sforzando_vst3_introspection: KSS_SFORZANDO_VST3 is not set \
                 (optional third-party VST3 validation)"
            );
            return;
        }
    };
    if !bwrap_available() {
        eprintln!("SKIP real_sforzando_vst3_introspection: bwrap is not available");
        return;
    }
    let dir = temp_dir("sforzando");
    let wrapper = write_bwrap_worker(&worker, &dir);
    let descriptor = PluginDescriptor::vst3_bundle(&plugin, "sforzando").unwrap();
    let mut host = PluginHost::with_vst3_worker_and_config(
        &wrapper,
        HostConfig {
            vst3_policy: Vst3Policy::Enabled,
            auto_recover: true,
        },
    );
    // 並列テストで他スレッドが子プロセスを fork した直後に、書き込んだばかりの
    // ラッパースクリプトが一時的に ETXTBSY になることがあるため短くリトライする。
    let mut attempts = 0;
    let id = loop {
        match host.load(&descriptor) {
            Ok(id) => break id,
            Err(PluginError::WorkerLaunch { ref message, .. })
                if message.contains("Text file busy") && attempts < 20 =>
            {
                attempts += 1;
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => panic!("sforzando.vst3 must load under bwrap: {e:?}"),
        }
    };

    // デフォルトでは SFZ 未ロードのため無音（音源を読んでいない状態の正常挙動）。
    let default_out = render_note(&mut host, id);
    let (d_peak, d_rms) = peak_rms(&default_out);
    assert!(
        d_peak < 0.01,
        "sforzando default (no SFZ loaded) must be silent, peak={d_peak}"
    );
    eprintln!("sforzando: default render silent (peak={d_peak:.6}, rms={d_rms:.6}; no SFZ loaded)");

    let buses = host.list_buses(id).expect("sforzando list_buses");
    assert_eq!(buses.inputs.len(), 0);
    assert_eq!(buses.outputs.len(), 1);
    let out = &buses.outputs[0];
    assert_eq!(out.channels, 2);
    assert_eq!(out.speaker_arrangement & 0x3, 0x3);
    eprintln!(
        "sforzando buses: inputs={} outputs={} out0(name={}, channels={}, arrangement=0x{:x})",
        buses.inputs.len(),
        buses.outputs.len(),
        out.name,
        out.channels,
        out.speaker_arrangement
    );

    let params = host.list_parameters(id).expect("sforzando list_parameters");
    assert!(
        params.len() >= 2000,
        "unexpected sforzando param count {}",
        params.len()
    );
    let bypass = params
        .iter()
        .find(|p| p.is_bypass())
        .expect("sforzando should expose a bypass parameter");
    assert_eq!(bypass.title, "Bypass");
    let macro0 = params.iter().find(|p| p.id == 0).expect("param id 0");
    assert_eq!(macro0.title, "MACRO_000");
    eprintln!(
        "sforzando params: count={} bypass_id={} bypass_title={} param0={}",
        params.len(),
        bypass.id,
        bypass.title,
        macro0.title
    );

    // sforzando は IUnitInfo のプログラムリストを公開しない（空リスト）。
    let programs = host.list_programs(id).expect("sforzando list_programs");
    assert!(
        programs.lists.is_empty(),
        "sforzando should expose no program lists"
    );
    let err = host.select_program(id, 0, 0).unwrap_err();
    assert!(matches!(err, PluginError::InvalidInput(_)), "{err}");
    eprintln!(
        "sforzando programs: units={} lists={} select_error={}",
        programs.units.len(),
        programs.lists.len(),
        err
    );

    // パラメータ設定・文字列・バイパス。
    // sforzando (clap-wrapper) は setParamNormalized の結果を
    // getParamNormalized へ即時反映しないため、設定が受理され保存状態が
    // 変化することで検証する（sfizz では normalized 即時反映を検証済み）。
    let saved_initial = host.save_state(id).expect("sforzando save_state initial");
    host.set_parameter(id, "0", 0.5)
        .expect("sforzando param 0 should be settable");
    let saved_after_param = host.save_state(id).expect("state after param");
    assert_ne!(
        saved_initial, saved_after_param,
        "setting sforzando param 0 should change plugin state"
    );
    let text = host.parameter_string(id, 0).expect("parameter_string");
    assert!(!text.is_empty());
    let err = host
        .set_parameter(id, "definitely_not_a_param", 0.5)
        .unwrap_err();
    assert!(matches!(err, PluginError::InvalidInput(_)), "{err}");
    host.set_bypass(id, true).expect("sforzando bypass on");
    let saved_bypass_on = host.save_state(id).expect("state after bypass on");
    assert_ne!(
        saved_after_param, saved_bypass_on,
        "bypass on should change sforzando state"
    );
    host.set_bypass(id, false).expect("sforzando bypass off");
    let saved_bypass_off = host.save_state(id).expect("state after bypass off");
    assert_ne!(
        saved_bypass_on, saved_bypass_off,
        "bypass off should change sforzando state"
    );
    eprintln!(
        "sforzando params: set_param_state_changed=true bypass_state_changed=true param_string={:?}",
        text
    );

    // 状態保存／復元（既定の無音状態でも状態バイト列が往復すること）。
    let saved = host.save_state(id).expect("sforzando save_state");
    assert!(saved.starts_with(b"KSSVST3\0"));
    assert!(!saved.is_empty());
    let mut restored = PluginHost::with_vst3_worker_and_config(
        &wrapper,
        HostConfig {
            vst3_policy: Vst3Policy::Enabled,
            auto_recover: true,
        },
    );
    let rid = restored
        .load_with_state(&descriptor, Some(&saved))
        .expect("sforzando state restore");
    let restored_params = restored.list_parameters(rid).expect("restored params");
    assert_eq!(restored_params.len(), params.len());
    eprintln!(
        "sforzando state: bytes={} restored_params={} param_string={:?}",
        saved.len(),
        restored_params.len(),
        text
    );

    let _ = std::fs::remove_dir_all(&dir);
}

fn wait_until(mut predicate: impl FnMut() -> bool, timeout: Duration) -> bool {
    let start = Instant::now();
    loop {
        if predicate() {
            return true;
        }
        if start.elapsed() >= timeout {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn xwininfo_ok(window_id: u64) -> bool {
    std::process::Command::new("xwininfo")
        .args(["-id", &format!("0x{window_id:x}")])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn xwininfo_text(window_id: u64) -> String {
    std::process::Command::new("xwininfo")
        .args(["-id", &format!("0x{window_id:x}")])
        .output()
        .map(|o| {
            format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            )
        })
        .unwrap_or_default()
}

fn window_in_root_tree(window_id: u64) -> bool {
    let output = std::process::Command::new("xwininfo")
        .args(["-root", "-tree"])
        .output();
    match output {
        Ok(o) => String::from_utf8_lossy(&o.stdout)
            .to_ascii_lowercase()
            .contains(&format!("0x{window_id:x}")),
        Err(_) => false,
    }
}

#[test]
fn real_sfizz_vst3_editor_open_close_or_skips_with_reason() {
    if std::env::var("KSS_VST3_EDITOR").ok().as_deref() == Some("skip") {
        eprintln!("SKIP real_sfizz_vst3_editor: KSS_VST3_EDITOR=skip");
        return;
    }
    let display = std::env::var("DISPLAY").unwrap_or_default();
    if display.trim().is_empty() {
        eprintln!(
            "SKIP real_sfizz_vst3_editor: DISPLAY is not set (X11 display required for IPlugView)"
        );
        return;
    }
    let worker = match env_path("KSS_VST3_WORKER") {
        Some(p) if p.is_file() => p,
        _ => {
            eprintln!("SKIP real_sfizz_vst3_editor: KSS_VST3_WORKER is not set or not a file");
            return;
        }
    };
    let plugin = match env_path("KSS_VST3_PLUGIN") {
        Some(p) if p.exists() => p,
        _ => {
            eprintln!("SKIP real_sfizz_vst3_editor: KSS_VST3_PLUGIN is not set or not found");
            return;
        }
    };
    // xwininfo で実ウィンドウを観測できること（到達不能 DISPLAY はスキップ）。
    match std::process::Command::new("xwininfo")
        .args(["-root", "-tree"])
        .output()
    {
        Ok(o) if o.status.success() => {}
        Ok(o) => {
            eprintln!(
                "SKIP real_sfizz_vst3_editor: xwininfo cannot query DISPLAY={display} (status={:?})",
                o.status.code()
            );
            return;
        }
        Err(e) => {
            eprintln!("SKIP real_sfizz_vst3_editor: xwininfo is not available: {e}");
            return;
        }
    }

    let descriptor = PluginDescriptor::vst3_bundle(&plugin, "sfizz").unwrap();
    let mut host = PluginHost::with_vst3_worker_and_config(
        &worker,
        HostConfig {
            vst3_policy: Vst3Policy::Enabled,
            auto_recover: true,
        },
    );
    let id = host.load(&descriptor).expect("real sfizz.vst3 must load");
    let window_id = host
        .open_editor(id)
        .expect("open_editor must succeed on X11");
    assert_ne!(window_id, 0);
    assert!(
        wait_until(|| xwininfo_ok(window_id), Duration::from_millis(2000)),
        "editor window 0x{window_id:x} did not appear on DISPLAY={display}"
    );
    assert!(
        window_in_root_tree(window_id),
        "editor window 0x{window_id:x} must be in xwininfo -root -tree"
    );
    let info = xwininfo_text(window_id);
    assert!(
        info.contains("KSS VST3 Editor") && info.to_ascii_lowercase().contains("sfizz"),
        "window title should contain plugin name and KSS VST3 Editor: {info}"
    );
    let title_line = info
        .lines()
        .find(|l| l.contains("KSS VST3 Editor"))
        .unwrap_or("")
        .trim()
        .to_string();
    eprintln!("editor opened: window=0x{window_id:x} line={title_line:?}");

    // 既に開いている場合の二重オープンは明示エラー。
    let err = host.open_editor(id).unwrap_err();
    assert!(matches!(err, PluginError::EditorUnavailable(_)), "{err}");

    // エディタ表示中も音声処理・パラメータ・列挙が動作すること。
    let samples_while_editor = render_note(&mut host, id);
    let (e_peak, e_rms) = peak_rms(&samples_while_editor);
    assert!(
        e_peak > 0.01,
        "audio while editor open must be non-silent: {e_peak}"
    );
    let params_while_editor = host
        .list_parameters(id)
        .expect("list_parameters while editor open");
    assert!(params_while_editor.len() >= 2000);
    host.set_parameter(id, "0", 0.8)
        .expect("set_parameter while editor open");
    let param_text = host
        .parameter_string(id, 0)
        .expect("parameter_string while editor open");
    assert!(!param_text.is_empty());
    eprintln!(
        "editor open concurrently: peak={e_peak:.6} rms={e_rms:.6} params={} param0_display={:?}",
        params_while_editor.len(),
        param_text
    );

    // エディタ表示中のクラッシュ隔離: abort でウィンドウも消え、ホストは生存・復旧。
    host.simulate_crash(id).expect("simulate_crash");
    assert!(host.is_crashed(id));
    assert!(
        wait_until(|| !xwininfo_ok(window_id), Duration::from_millis(2000)),
        "crashed worker's editor window 0x{window_id:x} should disappear"
    );
    let recovered = render_note(&mut host, id);
    let (r_peak, r_rms) = peak_rms(&recovered);
    assert!(
        r_peak > 0.01,
        "recovered audio must be non-silent: {r_peak}"
    );
    assert_eq!(host.recovery_count(id), Some(1));
    eprintln!(
        "editor crash isolation: window_gone=true recovered=true recovery_count=1 peak={r_peak:.6} rms={r_rms:.6}"
    );

    // 復旧後に再オープン → CLOSE_EDITOR でウィンドウ消滅、プラグインは生存。
    let window_id2 = host.open_editor(id).expect("reopen editor after recovery");
    assert_ne!(window_id2, 0);
    assert!(
        wait_until(|| xwininfo_ok(window_id2), Duration::from_millis(2000)),
        "reopened editor window 0x{window_id2:x} did not appear"
    );
    host.close_editor(id).expect("close_editor");
    assert!(
        wait_until(|| !xwininfo_ok(window_id2), Duration::from_millis(2000)),
        "editor window 0x{window_id2:x} should disappear after close_editor"
    );
    assert!(
        !window_in_root_tree(window_id2),
        "closed editor window must not remain in xwininfo root tree"
    );
    let err = host.close_editor(id).unwrap_err();
    assert!(matches!(err, PluginError::EditorUnavailable(_)), "{err}");
    let after_close = render_note(&mut host, id);
    let (a_peak, _) = peak_rms(&after_close);
    assert!(
        a_peak > 0.01,
        "audio after close_editor must be non-silent: {a_peak}"
    );
    eprintln!(
        "editor closed: window=0x{window_id2:x} gone=true plugin_alive=true peak={a_peak:.6}"
    );
}
