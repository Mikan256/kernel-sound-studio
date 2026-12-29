//! Kernel Sound Studio — GPUI シェル（T5）。
//!
//! `gpui=0.3.0` + `gpui-component=1.1.0`（固定）の DockArea シェルに、
//! マニフェスト駆動プロファイル（DAW/Score。`retro` は T37 で DAW に統合された
//! 後方互換エイリアス）と音声編集コンテナを載せる。
//!
//! - `--version` … バージョン表示のみ（画面なし）
//! - `--smoke [--profile daw|score|retro]` … ウィンドウを開かずに
//!   プロファイル初期化・再生・トリム・Undo を一巡させ、
//!   起動時間とピークメモリ（Linux: VmHWM）を表示する
//! - `--profile daw|score|retro` … GUI（既定 daw）

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use gpui::{AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};
use kss_app::ShellState;
use kss_app::ui::{SharedState, ShellView};
use kss_container_api::{ProfileId, ThemeRef};
use kss_container_score::ScoreEditorState;
use kss_core::SamplePos;
use kss_score_model::{NoteType, Step};

struct Cli {
    profile: ProfileId,
    smoke: bool,
    version: bool,
}

fn parse_cli() -> Result<Cli, String> {
    let mut cli = Cli {
        profile: ProfileId::Daw,
        smoke: false,
        version: false,
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--version" || arg == "-V" {
            cli.version = true;
        } else if arg == "--smoke" {
            cli.smoke = true;
        } else if arg == "--profile" {
            i += 1;
            let value = args.get(i).ok_or_else(|| {
                "--profile requires a value (daw|score; retro is a legacy DAW alias)".to_string()
            })?;
            cli.profile = ProfileId::parse(value).ok_or_else(|| {
                format!("unknown profile: {value} (expected daw|score, or legacy alias retro)")
            })?;
        } else if let Some(value) = arg.strip_prefix("--profile=") {
            cli.profile = ProfileId::parse(value).ok_or_else(|| {
                format!("unknown profile: {value} (expected daw|score, or legacy alias retro)")
            })?;
        } else {
            return Err(format!("unknown argument: {arg}"));
        }
        i += 1;
    }
    Ok(cli)
}

/// Linux のピーク常駐メモリ（VmHWM）。表示なければ `None`。
#[cfg(target_os = "linux")]
fn peak_rss_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            return rest.trim().strip_suffix(" kB")?.trim().parse().ok();
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
fn peak_rss_kib() -> Option<u64> {
    None
}

/// ヘッドレス・スモーク: ウィンドウを開かずにシェル状態を一巡させる。
fn run_smoke(profile: ProfileId) -> i32 {
    let started = Instant::now();
    let mut state = match ShellState::new(profile) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("[kss-smoke] failed to build shell state: {e}");
            return 1;
        }
    };
    let initialized: Vec<String> = state
        .initialized_ids()
        .iter()
        .map(|c| c.as_str().to_string())
        .collect();
    let assets = state.loaded_assets();
    let effective_profile = state.profile().map(|p| p.as_str()).unwrap_or("none");
    println!(
        "[kss-smoke] profile={} requested={} effective={} initialized=[{}] assets=[{}]",
        effective_profile,
        profile.as_str(),
        effective_profile,
        initialized.join(","),
        assets.join(",")
    );
    println!(
        "[kss-smoke] score assets loaded: {}",
        assets.contains(&"bravura-font")
    );

    // 音声編集コンテナが無いプロファイル（Score 等）では音声手順をスキップする。
    if state.audio_state().is_none() {
        if state.score_state().is_some() {
            if let Err(e) = run_score_smoke(&mut state) {
                eprintln!("[kss-smoke] score failed ({e})");
                return 1;
            }
            if let Err(e) = run_score_project_smoke(&mut state) {
                eprintln!("[kss-smoke] score project round-trip failed ({e})");
                return 1;
            }
            if let Err(e) = run_realtime_smoke(&mut state) {
                eprintln!("[kss-smoke] realtime output failed ({e})");
                return 1;
            }
        } else {
            println!("[kss-smoke] audio editor not in profile; skipping audio steps");
        }
        let elapsed = started.elapsed();
        match peak_rss_kib() {
            Some(kib) => {
                println!("[kss-smoke] startup+smoke elapsed={elapsed:?} peak_rss={kib} KiB")
            }
            None => println!("[kss-smoke] startup+smoke elapsed={elapsed:?} peak_rss=n/a"),
        }
        return 0;
    }

    // 音声編集コンテナの一巡: 再生→位置進行→停止→トリム→Undo→フェード。
    let steps: [(&str, &str); 6] = [
        ("transport.play", "play"),
        ("transport.stop", "stop"),
        ("audio.trim_end", "trim-end"),
        ("audio.undo", "undo"),
        ("audio.apply_fade", "apply-fade"),
        ("audio.undo", "undo-fade"),
    ];
    for (command, label) in steps {
        match state.execute_command(command) {
            Ok(result) => println!("[kss-smoke] {label}: ok ({result})"),
            Err(e) => {
                eprintln!("[kss-smoke] {label}: failed ({e})");
                return 1;
            }
        }
        if command == "transport.play" {
            match state.tick_preview(4_800) {
                Ok(n) => println!(
                    "[kss-smoke] preview rendered {n} samples, position={}",
                    state.host().transport().position.get()
                ),
                Err(e) => {
                    eprintln!("[kss-smoke] preview failed ({e})");
                    return 1;
                }
            }
        }
    }
    if let Some(audio) = state.audio_state()
        && let Some(p) = audio.selected_region_params()
    {
        println!(
            "[kss-smoke] region offset={} length={} fade_in={} fade_out={}",
            p.offset_samples, p.length_samples, p.fade_in_samples, p.fade_out_samples
        );
    }
    if let Err(e) = run_project_smoke(&mut state) {
        eprintln!("[kss-smoke] project round-trip failed ({e})");
        return 1;
    }
    if state.daw_state().is_some()
        && let Err(e) = run_timeline_smoke(&mut state)
    {
        eprintln!("[kss-smoke] timeline/mixer failed ({e})");
        return 1;
    }
    if state.daw_state().is_some()
        && let Err(e) = run_daw_smoke(&mut state)
    {
        eprintln!("[kss-smoke] daw failed ({e})");
        return 1;
    }
    if state.daw_state().is_some()
        && let Err(e) = run_mad_smoke(&mut state)
    {
        eprintln!("[kss-smoke] mad failed ({e})");
        return 1;
    }
    if state.retro_state().is_some()
        && let Err(e) = run_retro_smoke(&mut state)
    {
        eprintln!("[kss-smoke] retro failed ({e})");
        return 1;
    }
    if let Err(e) = run_realtime_smoke(&mut state) {
        eprintln!("[kss-smoke] realtime output failed ({e})");
        return 1;
    }
    let elapsed = started.elapsed();
    match peak_rss_kib() {
        Some(kib) => println!("[kss-smoke] startup+smoke elapsed={elapsed:?} peak_rss={kib} KiB"),
        None => println!("[kss-smoke] startup+smoke elapsed={elapsed:?} peak_rss=n/a"),
    }
    0
}

/// 実時間出力（cpal 既定デバイス、無ければ Null）のスモーク:
/// 接続 → 再生 → 位置進行を確認 → 停止 → 切断。
/// 再生コンテナの無いプロファイルではスキップする。
fn run_realtime_smoke(state: &mut ShellState) -> Result<(), String> {
    if state.audio_state().is_none() && state.score_state().is_none() && state.daw_state().is_none()
    {
        println!("[kss-smoke] realtime output: no playback container; skipping");
        return Ok(());
    }
    state.attach_audio_output(kss_audio_output::RealTimeOutput::try_new_default());
    let kind = state
        .audio_output_kind()
        .map(|k| k.label())
        .unwrap_or_else(|| "none".to_string());
    // T24: `KSS_AUDIO_OUTPUT=cpal` を明示した場合は Null フォールバックを
    // 成功とみなさない（実機検証が無言で素通りするのを防ぐ）。未設定時は
    // デバイス不在環境でも従来どおり Null で継続する。
    let cpal_explicit =
        std::env::var("KSS_AUDIO_OUTPUT").is_ok_and(|v| v.eq_ignore_ascii_case("cpal"));
    if cpal_explicit && state.audio_output_kind().is_some_and(|k| k.is_null()) {
        state.detach_audio_output();
        return Err(format!(
            "KSS_AUDIO_OUTPUT=cpal but output fell back to null ({kind})"
        ));
    }
    state.seek_playback(SamplePos::ZERO)?;
    state.execute_command("transport.play")?;
    let start = Instant::now();
    let mut advanced;
    loop {
        state.tick_preview(0)?;
        advanced = state.host().transport().position.get() > 0;
        if advanced {
            break;
        }
        if start.elapsed() > std::time::Duration::from_secs(5) {
            state.execute_command("transport.stop")?;
            state.detach_audio_output();
            return Err("realtime position did not advance".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    state.execute_command("transport.stop")?;
    let end_position = state.host().transport().position.get();
    // 画面鍵盤のライブ試聴（押下→ポンプ側で発音公開→離す）と MIDI 状態確認。
    // MIDI 不在・機能無効でもスモークは継続する。
    state.keyboard_press(60, 100)?;
    if !state.keyboard().is_pressed(60) {
        state.keyboard_release_all();
        state.detach_audio_output();
        return Err("keyboard press was not registered".into());
    }
    {
        let kstart = Instant::now();
        while !state.live_active_notes().contains(&60) {
            state.tick_preview(0)?;
            if kstart.elapsed() > std::time::Duration::from_secs(2) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    let audition_active = state.live_active_notes().contains(&60);
    state.keyboard_release(60)?;
    let midi_status = state.try_start_midi_input();
    state.set_live_gain_db(-6.0)?;
    state.set_live_gain_db(0.0)?;
    // T24: コールバック／レンダのエラーが立っていれば成功とみなさない。
    let has_error = state.audio_output_snapshot().is_some_and(|s| s.has_error);
    state.detach_audio_output();
    if has_error {
        return Err("realtime output reported an error".into());
    }
    println!(
        "[kss-smoke] realtime output kind={kind} position={end_position} advanced={advanced} has_error=false"
    );
    println!("[kss-smoke] keyboard audition active60={audition_active} (midi: {midi_status})");
    if !audition_active {
        return Err("keyboard audition note did not reach the pump".into());
    }
    Ok(())
}

/// DAW タイムライン＋ミキサーのヘッドレス・スモーク:
/// 2 トラック配置 → ミックス → WAV 再読込一致 → 分割/Undo を一巡させる。
fn run_timeline_smoke(state: &mut ShellState) -> Result<(), String> {
    use kss_core::SamplePos;
    use kss_engine::{AudioBuffer, decode_wav, encode_wav_pcm16};

    fn constant_wav(value: f32, frames: usize) -> Vec<u8> {
        let mut buf = AudioBuffer::new(48_000, 1, frames).unwrap();
        buf.samples_mut().fill(value);
        encode_wav_pcm16(&buf)
    }

    println!("[kss-smoke] timeline: two-track mix -> wav reload -> split/undo");
    let (track_count, region_count, frames) = {
        let daw = state.daw_state_mut().ok_or("daw not initialized")?;
        let t1 = daw.add_track("Smoke Left")?;
        daw.import_wav_bytes_into_track(
            t1,
            "smoke-left.wav",
            constant_wav(0.5, 480),
            None,
            SamplePos::ZERO,
        )?;
        let r2 =
            daw.import_wav_new_track("smoke-right.wav", constant_wav(-0.25, 480), SamplePos::ZERO)?;
        let t2 = daw
            .document()
            .region(r2)
            .ok_or("region missing")?
            .track_id();
        daw.set_track_mix(t1, -6.020_599_913_279_624, -1.0)?;
        daw.set_track_mix(t2, 0.0, 1.0)?;
        daw.set_master_gain(-6.020_599_913_279_624)?;
        let mix = daw.mix_buffer()?;
        let wav = daw.mix_wav_bytes()?;
        let decoded = decode_wav(&wav).map_err(|e| format!("decode mix: {e}"))?;
        if decoded.frames() != mix.frames() || decoded.channels() != 2 {
            return Err(format!(
                "mix reload mismatch: frames {} vs {}, channels {}",
                decoded.frames(),
                mix.frames(),
                decoded.channels()
            ));
        }
        // 左は 0.125、右は -0.125 が再読込でも保たれる。
        for f in [0usize, 240] {
            if (decoded.sample(f, 0) - 0.125).abs() > 2.0 / 32_768.0
                || (decoded.sample(f, 1) + 0.125).abs() > 2.0 / 32_768.0
            {
                return Err(format!(
                    "mix reload sample mismatch at frame {f}: L={} R={}",
                    decoded.sample(f, 0),
                    decoded.sample(f, 1)
                ));
            }
        }
        let new_id = daw.split_region(daw.timeline_regions()[0].id, SamplePos(240))?;
        let after_split = daw.timeline_regions().len();
        daw.undo()?;
        if daw.timeline_regions().len() != after_split - 1 {
            return Err("timeline split undo did not restore region count".into());
        }
        // 分割でできた右リージョンは Undo で消えている。
        if daw.document().region(new_id).is_some() {
            return Err("timeline split undo kept right region".into());
        }
        (
            daw.document().track_count(),
            daw.timeline_regions().len(),
            mix.frames(),
        )
    };
    println!(
        "[kss-smoke] timeline tracks={track_count} regions={region_count} mix_frames={frames}"
    );
    Ok(())
}

/// DAW プロファイルのヘッドレス・スモーク:
/// ピアノロール MIDI 編集の Undo/Redo → ビット低減切替 → プラグイン挿入・状態保存・復旧。
fn run_daw_smoke(state: &mut ShellState) -> Result<(), String> {
    println!(
        "[kss-smoke] daw: note add -> delete -> undo -> redo -> bit reduction -> plugin insert/save/recover"
    );
    state.execute_command("daw.add_note")?;
    if state.daw_state().map(|d| d.notes().len()) != Some(1) {
        return Err("daw.add_note did not create exactly one note".into());
    }
    state.execute_command("daw.delete_note")?;
    if state.daw_state().map(|d| d.notes().len()) != Some(0) {
        return Err("daw.delete_note did not remove the selected note".into());
    }
    state.execute_command("daw.undo")?;
    if state.daw_state().map(|d| d.notes().len()) != Some(1) {
        return Err("daw.undo did not restore the deleted note".into());
    }
    state.execute_command("daw.redo")?;
    if state.daw_state().map(|d| d.notes().len()) != Some(0) {
        return Err("daw.redo did not re-delete the note".into());
    }
    state.execute_command("daw.add_note")?;

    // T37 統合状態では DAW も Retro 既定のビット低減（8bit/24kHz）で開始する。
    let bit_on = state
        .daw_state()
        .and_then(|d| d.bit_reduction())
        .ok_or_else(|| "daw default bit reduction should be enabled".to_string())?;
    if bit_on.bit_depth != 8 || bit_on.target_sample_rate != 24_000 {
        return Err(format!("unexpected bit reduction params: {bit_on:?}"));
    }
    state.execute_command("daw.toggle_bit_reduction")?;
    if state.daw_state().and_then(|d| d.bit_reduction()).is_some() {
        return Err("daw.toggle_bit_reduction did not disable FX".into());
    }
    state.execute_command("daw.toggle_bit_reduction")?;
    if state.daw_state().and_then(|d| d.bit_reduction()).is_none() {
        return Err("daw.toggle_bit_reduction did not re-enable FX".into());
    }

    state.execute_command("daw.insert_plugin")?;
    if state.daw_state().map(|d| d.plugin_chain().len()) != Some(1) {
        return Err("daw.insert_plugin did not add a plugin".into());
    }
    let saved = state.execute_command("daw.save_plugin_state")?;
    if state.daw_saved_plugin_states() != 1 {
        return Err(format!(
            "unexpected saved plugin state count: {}",
            state.daw_saved_plugin_states()
        ));
    }
    let recovered = state.execute_command("daw.recover_plugin")?;
    let latency = state
        .daw_state()
        .and_then(|d| d.total_latency_samples().ok())
        .unwrap_or(0);
    println!(
        "[kss-smoke] daw notes={} bit_reduction={:?} plugins={} saved=({saved}) recover=({recovered}) latency={}",
        state.daw_state().map(|d| d.notes().len()).unwrap_or(0),
        bit_on,
        state
            .daw_state()
            .map(|d| d.plugin_chain().len())
            .unwrap_or(0),
        latency
    );
    // v2 永続化: SFZ パス・ビット低減・プラグイン状態が保存→再起動想定→復元される。
    {
        let dir = std::env::temp_dir().join(format!(
            "kss-daw-persist-smoke-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).map_err(|e| format!("temp dir: {e}"))?;
        let sfz = dir.join("smoke.sfz");
        std::fs::write(&sfz, "<region> sample=x.wav\n").map_err(|e| format!("write sfz: {e}"))?;
        state.set_daw_sfz_file(&sfz)?;
        if state.daw_state().and_then(|d| d.bit_reduction()).is_none() {
            state.execute_command("daw.toggle_bit_reduction")?;
        }
        let text = kss_app::project::project_to_json_string(state)?;
        let mut fresh = ShellState::new(ProfileId::Daw)?;
        fresh.load_project_str(&text, Some(&dir))?;
        let fresh_sfz = fresh
            .daw_state()
            .and_then(|d| d.sfz_path())
            .map(|p| p.to_path_buf());
        let expected_sfz = std::fs::canonicalize(&sfz).unwrap_or(sfz.clone());
        if fresh_sfz.as_deref() != Some(expected_sfz.as_path()) {
            return Err(format!(
                "daw v2 sfz path not restored: {fresh_sfz:?} != {expected_sfz:?}"
            ));
        }
        if fresh.daw_state().and_then(|d| d.bit_reduction()).is_none() {
            return Err("daw v2 bit reduction not restored".into());
        }
        if fresh.daw_state().map(|d| d.plugin_chain().len()) != Some(1) {
            return Err("daw v2 plugin chain not restored".into());
        }
        println!("[kss-smoke] daw v2 persistence round-trip ok (sfz/bit-reduction/plugin)");
        state.clear_daw_sfz()?;
        // 既定（統合 Retro のビット低減 ON）へ戻して後続スモークへ渡す。
        if state.daw_state().and_then(|d| d.bit_reduction()).is_none() {
            state.execute_command("daw.toggle_bit_reduction")?;
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    // T38: 実 VST3（sfizz.vst3）の UI/コマンド経路・パラメータ・状態保存・非無音処理・
    // プロジェクト往復を可能な環境で検証する。環境未設定/ワーカー不在は理由付きスキップ。
    {
        let plugin = std::env::var_os("KSS_VST3_PLUGIN").map(std::path::PathBuf::from);
        let worker = std::env::var_os("KSS_VST3_WORKER")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../native/vst3-worker/kss-vst3-worker")
            });
        match plugin {
            Some(path) if path.exists() && worker.is_file() => {
                state.set_vst3_plugin_path(path.to_string_lossy());
                let msg = state.execute_command("daw.insert_vst3_plugin")?;
                let chain = state
                    .daw_state()
                    .map(|d| d.plugin_chain().to_vec())
                    .unwrap_or_default();
                let vst3_id = *chain
                    .last()
                    .ok_or_else(|| "vst3 insert produced empty chain".to_string())?;
                let format = state
                    .daw_state()
                    .and_then(|d| d.plugin_host().descriptor(vst3_id))
                    .map(|d| d.format);
                if format != Some(kss_container_daw::PluginFormat::Vst3) {
                    return Err(format!("expected VST3 descriptor after insert: {msg}"));
                }
                let param_msg = state.set_last_plugin_parameter("0", 0.6)?;
                let params = state.plugin_parameter_list(vst3_id)?;
                if params.is_empty() {
                    return Err("VST3 list_parameters returned empty".into());
                }
                let param_display = state
                    .plugin_parameter_string(vst3_id, params[0].id)
                    .unwrap_or_default();
                let programs = state.plugin_program_list(vst3_id)?;
                let program_status = if let Some(list) = programs.lists.first() {
                    let program_index = list.programs.first().map(|p| p.index).unwrap_or(0);
                    let msg = state.select_plugin_program(vst3_id, list.id, program_index)?;
                    format!(
                        "lists={} programs={} select=({msg})",
                        programs.lists.len(),
                        programs
                            .lists
                            .iter()
                            .map(|l| l.programs.len())
                            .sum::<usize>()
                    )
                } else {
                    "lists=0（program list data 非対応）".to_string()
                };
                let saved_msg = state.execute_command("daw.save_plugin_state")?;
                let prev_bit = state.daw_state().and_then(|d| d.bit_reduction());
                let peak_live = {
                    let daw = state
                        .daw_state_mut()
                        .ok_or_else(|| "DAW state missing".to_string())?;
                    daw.set_bit_reduction(None)?;
                    let mut samples = vec![0.0f32; 16_000 * 2];
                    let events = [
                        kss_container_daw::PluginEvent {
                            frame: 0,
                            kind: kss_container_daw::PluginEventKind::NoteOn {
                                note: 60,
                                velocity: 110,
                            },
                        },
                        kss_container_daw::PluginEvent {
                            frame: 12_000,
                            kind: kss_container_daw::PluginEventKind::NoteOff { note: 60 },
                        },
                    ];
                    daw.process_audio_with_events(&mut samples, 2, 48_000, &events)?;
                    daw.set_bit_reduction(prev_bit)?;
                    samples.iter().fold(0.0f32, |a, s| a.max(s.abs()))
                };
                if peak_live <= 0.001 {
                    return Err(format!("VST3 output appears silent: peak={peak_live}"));
                }
                let dir = std::env::temp_dir().join(format!(
                    "kss-vst3-persist-smoke-{}-{}",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_nanos())
                        .unwrap_or(0)
                ));
                std::fs::create_dir_all(&dir).map_err(|e| format!("temp dir: {e}"))?;
                let preset_dir = dir.join("presets");
                let preset_msg = (|| -> Result<String, String> {
                    let save = state.save_current_preset_in(&preset_dir, "SmokePreset")?;
                    let load = state.load_plugin_preset_in(&preset_dir, "SmokePreset")?;
                    let del = state.delete_plugin_preset_in(&preset_dir, "SmokePreset")?;
                    Ok(format!("{save} / {load} / {del}"))
                })()?;
                let editor_status = if std::env::var("DISPLAY")
                    .ok()
                    .is_some_and(|d| !d.trim().is_empty())
                {
                    let window = state.open_plugin_editor(vst3_id)?;
                    let open_status = format!("open window=0x{window:x}");
                    state.close_plugin_editor(vst3_id)?;
                    format!("{open_status} / closed")
                } else {
                    "skipped: DISPLAY 未設定".to_string()
                };
                let text = kss_app::project::project_to_json_string(state)?;
                let mut fresh = ShellState::new(ProfileId::Daw)?;
                fresh.load_project_str(&text, Some(&dir))?;
                let fresh_chain = fresh
                    .daw_state()
                    .map(|d| d.plugin_chain().to_vec())
                    .unwrap_or_default();
                if fresh_chain.len() != chain.len() {
                    return Err(format!(
                        "vst3 project plugin chain not restored: {} != {}",
                        fresh_chain.len(),
                        chain.len()
                    ));
                }
                let restored_vst3 = fresh
                    .daw_state()
                    .and_then(|d| d.plugin_host().descriptor(*fresh_chain.last().unwrap()))
                    .map(|d| d.format);
                if restored_vst3 != Some(kss_container_daw::PluginFormat::Vst3) {
                    return Err("vst3 descriptor not restored after reload".into());
                }
                let peak_restored = {
                    let daw = fresh
                        .daw_state_mut()
                        .ok_or_else(|| "fresh DAW state missing".to_string())?;
                    daw.set_bit_reduction(None)?;
                    let mut samples = vec![0.0f32; 16_000 * 2];
                    let events = [
                        kss_container_daw::PluginEvent {
                            frame: 0,
                            kind: kss_container_daw::PluginEventKind::NoteOn {
                                note: 60,
                                velocity: 110,
                            },
                        },
                        kss_container_daw::PluginEvent {
                            frame: 12_000,
                            kind: kss_container_daw::PluginEventKind::NoteOff { note: 60 },
                        },
                    ];
                    daw.process_audio_with_events(&mut samples, 2, 48_000, &events)?;
                    samples.iter().fold(0.0f32, |a, s| a.max(s.abs()))
                };
                if peak_restored <= 0.001 {
                    return Err(format!(
                        "restored VST3 output appears silent: peak={peak_restored}"
                    ));
                }
                println!(
                    "[kss-smoke] vst3 ok: format=VST3 latency={} params={} display=({param_display}) programs=({program_status}) preset=({preset_msg}) editor=({editor_status}) state_saved=2 live_peak={peak_live:.4} restored_peak={peak_restored:.4} param=({param_msg}) save=({saved_msg})",
                    state
                        .daw_state()
                        .and_then(|d| d.total_latency_samples().ok())
                        .unwrap_or(0),
                    params.len()
                );
                state.execute_command("daw.remove_plugin")?;
                let _ = std::fs::remove_dir_all(&dir);
            }
            Some(path) => println!(
                "[kss-smoke] vst3 skipped: KSS_VST3_PLUGIN={} worker={}（存在しないためスキップ）",
                path.display(),
                worker.display()
            ),
            None => println!(
                "[kss-smoke] vst3 skipped: KSS_VST3_PLUGIN 未設定（実 VST3 検証は環境設定時に実行）"
            ),
        }
    }
    // 後続の実時間スモークが音声編集のデモ音源へフォールバックできるようノートを片付ける。
    while let Some(first) = state
        .daw_state()
        .and_then(|d| d.notes().first().map(|n| n.id))
    {
        if let Some(daw) = state.daw_state_mut() {
            let _ = daw.select_note(Some(first));
            daw.delete_selected_note()?;
        } else {
            break;
        }
    }
    Ok(())
}

/// 音MAD のヘッドレス・スモーク:
/// WAV 取込 → 波形ピーク → スライス／パッド／パターン編集 → Undo/Redo →
/// レンダリング／WAV 書出 → Null 出力でのスライス／パターン試聴 → プロジェクト往復。
fn run_mad_smoke(state: &mut ShellState) -> Result<(), String> {
    use kss_engine::{AudioBuffer, encode_wav_pcm16};

    println!(
        "[kss-smoke] mad: import -> peaks -> slice/pad/pattern edit -> undo/redo -> render/export -> preview -> project"
    );
    let mut source =
        AudioBuffer::new(48_000, 1, 48_000).map_err(|e| format!("mad smoke buf: {e}"))?;
    source.samples_mut().fill(0.25);
    let bytes = encode_wav_pcm16(&source);
    let slice = state.mad_import_audio_bytes("mad-smoke.wav", bytes, None)?;
    let media_id = state
        .mad_state()
        .and_then(|m| m.slice(&slice))
        .map(|s| s.media_id)
        .ok_or_else(|| "mad smoke slice missing after import".to_string())?;
    let peaks = state.mad_peaks(media_id, 16)?;
    if peaks.len() != 16 || !peaks.iter().any(|p| p.abs_max() > 0.1) {
        return Err("mad peaks were not computed".into());
    }

    state.mad_update_slice(
        &slice,
        kss_container_daw::MadSliceUpdate {
            pitch: Some(2),
            fade_in: Some(8),
            ..Default::default()
        },
    )?;
    state.mad_assign_pad(0, Some(slice.clone()))?;
    state.mad_select_slice(Some(slice.clone()))?;
    state.mad_toggle_step(0, Some(slice.clone()))?;
    state.mad_set_step_pitch(0, 1)?;
    state.mad_set_step_velocity(0, 110)?;
    state.mad_set_bpm(132.0)?;
    if !state.mad_can_undo() {
        return Err("mad undo history missing".into());
    }
    if !state.mad_undo() || !state.mad_redo() {
        return Err("mad undo/redo did not toggle".into());
    }

    let rendered = state.mad_render_slice(&slice)?;
    let pattern = state.mad_render_pattern(1)?;
    if rendered.is_silent() || pattern.is_silent() {
        return Err("mad render unexpectedly silent".into());
    }

    let dir = std::env::temp_dir().join(format!(
        "kss-mad-smoke-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).map_err(|e| format!("mad smoke temp dir: {e}"))?;
    let wav_path = dir.join("mad-smoke.wav");
    state.mad_export_wav(1, &wav_path)?;
    let wav_len = std::fs::metadata(&wav_path)
        .map_err(|e| format!("mad smoke wav metadata: {e}"))?
        .len();
    if wav_len <= 44 {
        return Err("mad exported wav is empty".into());
    }

    state.attach_audio_output(kss_audio_output::RealTimeOutput::new_null());
    let preview_result = (|| -> Result<(), String> {
        state.mad_preview_slice(&slice)?;
        let start = Instant::now();
        loop {
            let _ = state.tick_preview(0)?;
            if state
                .audio_output_snapshot()
                .is_some_and(|s| s.has_source && s.playing && s.position.get() > 0)
            {
                break;
            }
            if start.elapsed() > std::time::Duration::from_secs(5) {
                return Err("mad slice preview did not advance".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        state.mad_stop_preview()?;
        state.mad_preview_pattern(1)?;
        let start = Instant::now();
        loop {
            let _ = state.tick_preview(0)?;
            if state
                .audio_output_snapshot()
                .is_some_and(|s| s.has_source && s.playing && s.position.get() > 0)
            {
                break;
            }
            if start.elapsed() > std::time::Duration::from_secs(5) {
                return Err("mad pattern preview did not advance".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // 通常の編集リフレッシュで音MAD 試聴音源を差し替えない。
        state.notify_daw_edit();
        if !state.audio_output_snapshot().is_some_and(|s| s.has_source) {
            return Err("mad preview source was lost on refresh".into());
        }
        state.mad_stop_preview()?;
        Ok(())
    })();
    state.detach_audio_output();
    if let Err(e) = preview_result {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(e);
    }

    let saved_mad = state
        .daw_state()
        .map(|d| d.mad_to_json())
        .ok_or_else(|| "mad smoke DAW state missing".to_string())?;
    let text = kss_app::project::project_to_json_string(state)?;
    let mut fresh = ShellState::new(ProfileId::Daw)?;
    fresh.load_project_str(&text, Some(&dir))?;
    let fresh_mad = fresh
        .daw_state()
        .map(|d| d.mad_to_json())
        .ok_or_else(|| "mad smoke fresh DAW state missing".to_string())?;
    if fresh_mad != saved_mad {
        let _ = std::fs::remove_dir_all(&dir);
        return Err("mad project round-trip did not restore daw_settings.mad".into());
    }
    let _ = std::fs::remove_dir_all(&dir);

    println!(
        "[kss-smoke] mad ok: slices={} pads={} bpm={:.1} slice_frames={} pattern_frames={} peaks={} wav_bytes={}",
        state.mad_state().map(|m| m.slices.len()).unwrap_or(0),
        state
            .mad_state()
            .map(|m| m.pads.iter().filter(|p| p.is_some()).count())
            .unwrap_or(0),
        state.mad_state().map(|m| m.pattern.bpm).unwrap_or(0.0),
        rendered.frames(),
        pattern.frames(),
        peaks.len(),
        wav_len
    );
    Ok(())
}

/// Retro プロファイルのヘッドレス・スモーク:
/// ピアノロール MIDI 編集（Undo/Redo）、SFZ 未指定エラー、ビット低減切替、
/// 実 sfizz_render がある環境では非無音オフラインレンダ＋Null 出力再生まで確認する。
fn run_retro_smoke(state: &mut ShellState) -> Result<(), String> {
    println!(
        "[kss-smoke] retro: note add/delete/undo/redo -> sfz missing error -> bit reduction -> sfz render"
    );
    state.execute_command("retro.add_note")?;
    if state.retro_state().map(|r| r.notes().len()) != Some(1) {
        return Err("retro.add_note did not create exactly one note".into());
    }
    state.execute_command("retro.delete_note")?;
    if state.retro_state().map(|r| r.notes().len()) != Some(0) {
        return Err("retro.delete_note did not remove the selected note".into());
    }
    state.execute_command("retro.undo")?;
    if state.retro_state().map(|r| r.notes().len()) != Some(1) {
        return Err("retro.undo did not restore the deleted note".into());
    }
    state.execute_command("retro.redo")?;
    if state.retro_state().map(|r| r.notes().len()) != Some(0) {
        return Err("retro.redo did not re-delete the note".into());
    }
    state.execute_command("retro.add_note")?;

    // SFZ 未指定時はノート再生が明示エラーになる。
    let missing_err = state
        .retro_state_mut()
        .ok_or_else(|| "retro container not initialized".to_string())?
        .build_playback()
        .err()
        .ok_or_else(|| "retro playback without SFZ unexpectedly succeeded".to_string())?;
    if !missing_err.contains("SFZ") {
        return Err(format!("unexpected SFZ missing error: {missing_err}"));
    }
    println!("[kss-smoke] retro sfz missing error: {missing_err}");

    // 既定はビット低減 ON。OFF→ON を往復確認。
    if state
        .retro_state()
        .and_then(|r| r.bit_reduction())
        .is_none()
    {
        return Err("retro default bit reduction should be enabled".into());
    }
    state.execute_command("retro.toggle_bit_reduction")?;
    if state
        .retro_state()
        .and_then(|r| r.bit_reduction())
        .is_some()
    {
        return Err("retro.toggle_bit_reduction did not disable FX".into());
    }
    state.execute_command("retro.toggle_bit_reduction")?;
    let bit_on = state
        .retro_state()
        .and_then(|r| r.bit_reduction())
        .ok_or_else(|| "retro.toggle_bit_reduction did not enable FX".to_string())?;

    // パターン編集（SFZ 無しで可能）: toggle -> undo/redo -> クリア往復。
    state.execute_command("retro.pattern_toggle.0")?;
    state.execute_command("retro.pattern_toggle.4")?;
    state.execute_command("retro.pattern_note_up")?;
    state.execute_command("retro.pattern_velocity_up")?;
    let pat = state
        .retro_state()
        .map(|r| r.pattern().clone())
        .ok_or_else(|| "retro container not initialized".to_string())?;
    if !pat.step(0).map(|s| s.on).unwrap_or(false) || pat.step(4).map(|s| s.on) != Some(true) {
        return Err("retro pattern toggle did not enable steps 0/4".into());
    }
    state.execute_command("retro.pattern_undo")?; // velocity 戻し
    state.execute_command("retro.pattern_redo")?;
    println!("[kss-smoke] retro pattern edit/undo/redo ok");

    // T25: SFZ 環境変数が明示された検証実行では、レンダラ未解決や
    // CLAP 優先でないことをスキップ／フォールバックで握り潰さない。
    let sfz_env_explicit = ["KSS_SFIZZ_CLAP", "KSS_CLAP_WORKER", "KSS_SFIZZ_RENDER"]
        .iter()
        .any(|k| std::env::var_os(k).is_some());
    let clap_env_explicit = ["KSS_SFIZZ_CLAP", "KSS_CLAP_WORKER"]
        .iter()
        .any(|k| std::env::var_os(k).is_some());
    match (
        kss_engine::resolve_sfizz_render(),
        kss_engine::resolve_sfizz_clap(),
        kss_engine::resolve_clap_worker(),
    ) {
        (render, clap, worker) if render.is_ok() || (clap.is_ok() && worker.is_ok()) => {
            let exe = render.unwrap_or_else(|_| clap.unwrap());
            let dir = std::env::temp_dir().join(format!(
                "kss-retro-smoke-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
            std::fs::create_dir_all(&dir).map_err(|e| format!("temp dir: {e}"))?;
            let sample = kss_engine::reference_tone(48_000, 1, 24_000, 440.0)
                .map_err(|e| format!("reference tone: {e}"))?;
            std::fs::write(dir.join("smoke.wav"), kss_engine::encode_wav_pcm16(&sample))
                .map_err(|e| format!("write sample: {e}"))?;
            let sfz = dir.join("smoke.sfz");
            std::fs::write(
                &sfz,
                "<region> sample=smoke.wav lokey=0 hikey=127 pitch_keycenter=60\n",
            )
            .map_err(|e| format!("write sfz: {e}"))?;

            state.set_retro_sfz_file(&sfz)?;
            let buf = state
                .retro_state()
                .ok_or_else(|| "retro container not initialized".to_string())?
                .render_preview_buffer(48_000)?;
            if buf.is_silent() || buf.peak() <= 0.001 {
                return Err(format!(
                    "retro sfizz render was silent (peak={})",
                    buf.peak()
                ));
            }
            println!(
                "[kss-smoke] retro sfizz render ok: frames={} peak={:.6} rms={:.6} exe={}",
                buf.frames(),
                buf.peak(),
                buf.rms(),
                exe.display()
            );

            // パターン試聴（CLAP 優先レンダ）＋ライブキュー投入まで確認。
            let preview_label = state.execute_command("retro.pattern_preview")?;
            println!("[kss-smoke] retro pattern preview: {preview_label}");
            if !preview_label.contains("sfizz") {
                return Err(format!(
                    "unexpected pattern preview backend: {preview_label}"
                ));
            }
            // CLAP 環境変数が明示された実行では CLAP バックエンドが選ばれること。
            if clap_env_explicit && !preview_label.contains("CLAP worker") {
                return Err(format!(
                    "KSS_SFIZZ_CLAP/KSS_CLAP_WORKER explicitly set but pattern preview did not use CLAP worker: {preview_label}"
                ));
            }

            // v2 永続化: SFZ パス・ビット低減が保存→再起動想定→復元される。
            {
                let text = kss_app::project::project_to_json_string(state)?;
                let mut fresh = ShellState::new(ProfileId::Retro)?;
                fresh.load_project_str(&text, Some(&dir))?;
                let fresh_sfz = fresh
                    .retro_state()
                    .and_then(|r| r.sfz_path())
                    .map(|p| p.to_path_buf());
                let expected_sfz = std::fs::canonicalize(&sfz).unwrap_or(sfz.clone());
                if fresh_sfz.as_deref() != Some(expected_sfz.as_path()) {
                    return Err(format!(
                        "retro v2 sfz path not restored: {fresh_sfz:?} != {expected_sfz:?}"
                    ));
                }
                if fresh
                    .retro_state()
                    .and_then(|r| r.bit_reduction())
                    .is_none()
                {
                    return Err("retro v2 bit reduction not restored".into());
                }
                let fresh_pat_on = fresh
                    .retro_state()
                    .and_then(|r| r.pattern().step(0))
                    .map(|s| s.on)
                    .unwrap_or(false);
                if !fresh_pat_on {
                    return Err("retro v2 pattern step0 not restored".into());
                }
                println!(
                    "[kss-smoke] retro v2 persistence round-trip ok (sfz/bit-reduction/pattern)"
                );
            }

            // Null 出力経由の再生で位置が進むことまで確認。
            state.attach_audio_output(kss_audio_output::RealTimeOutput::new_null());
            state.execute_command("transport.play")?;
            let start = Instant::now();
            loop {
                state.tick_preview(0)?;
                if state.host().transport().position.get() > 0 {
                    break;
                }
                if start.elapsed() > std::time::Duration::from_secs(5) {
                    state.execute_command("transport.stop")?;
                    state.detach_audio_output();
                    return Err("retro playback position did not advance".into());
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            state.execute_command("transport.stop")?;
            state.detach_audio_output();
            state.clear_retro_sfz()?;
            let _ = std::fs::remove_dir_all(&dir);
        }
        _ => {
            if sfz_env_explicit {
                return Err(
                    "SFZ env explicitly set but no renderer resolved (sfizz_render or sfizz.clap+kss-clap-worker)"
                        .into(),
                );
            }
            println!(
                "[kss-smoke] retro sfizz render skipped (environment-dependent): no sfizz_render and no sfizz.clap/kss-clap-worker"
            );
        }
    }

    // 後続の実時間スモークが音声編集のデモ音源へフォールバックできるようノートを片付ける。
    while let Some(first) = state
        .retro_state()
        .and_then(|r| r.notes().first().map(|n| n.id))
    {
        if let Some(retro) = state.retro_state_mut() {
            let _ = retro.select_note(Some(first));
            retro.delete_selected_note()?;
        } else {
            break;
        }
    }
    println!(
        "[kss-smoke] retro ok notes_cleaned={} bit_reduction={:?}",
        state.retro_state().map(|r| r.notes().len()).unwrap_or(0),
        bit_on
    );
    Ok(())
}

/// Score プロファイルのヘッドレス・スモーク:
/// 新規譜面 → 音符入力・編集 → Undo/Redo → 再生カーソル → MusicXML 書出→再取込。
fn run_score_smoke(state: &mut ShellState) -> Result<(), String> {
    println!("[kss-smoke] score: new -> notes -> edit -> undo -> cursor -> musicxml");
    state.execute_command("score.new")?;
    let (note_count, xml_len, reimported_notes, cursor_info) = {
        let score = state
            .score_state_mut()
            .ok_or_else(|| "score editor not initialized".to_string())?;
        score.set_input_duration(NoteType::Quarter, 0);
        for (step, acc) in [
            (Step::C, None),
            (Step::D, None),
            (Step::E, None),
            (Step::F, None),
        ] {
            score.insert_pitch(step, 4, acc)?;
        }
        let first = score.score().notes().next().unwrap().id();
        score.select_note(first)?;
        score.set_selected_pitch(Step::G, 4, None)?;
        score.undo()?;
        score.redo()?;
        score.undo()?;
        let notes = score.score().note_count();
        score.set_playback_sample(SamplePos(24_000));
        let cursor = score.playback_cursor();
        let cursor_info = format!(
            "tick={} page={} system={} x={:.1}",
            cursor.tick, cursor.page, cursor.system, cursor.x
        );
        let xml = score.export_musicxml();
        let mut imported = ScoreEditorState::new_score();
        imported.import_musicxml(&xml)?;
        (notes, xml.len(), imported.score().note_count(), cursor_info)
    };
    println!(
        "[kss-smoke] score notes={note_count} cursor=({cursor_info}) musicxml={xml_len} bytes reimported={reimported_notes}"
    );
    state.execute_command("transport.play")?;
    state.tick_preview(2_400)?;
    let pos = state.host().transport().position.get();
    state.execute_command("transport.stop")?;
    println!("[kss-smoke] score playback cursor advanced to sample={pos}");
    if note_count != 4 || reimported_notes != 4 {
        return Err(format!(
            "unexpected note count after score smoke: {note_count}/{reimported_notes}"
        ));
    }
    Ok(())
}

/// プロジェクト JSON 往復（DAW プロファイル）: 保存 → 新しいシェルへ読込 →
/// 意味保持を確認し、読込後に新規編集＋Undo が効くことまで一巡させる。
/// （実ファイルの WAV/MusicXML/プロジェクト往復は各クレートの統合テストで検証する。）
fn run_project_smoke(state: &mut ShellState) -> Result<(), String> {
    state.execute_command("audio.trim_end")?;
    state.execute_command("audio.apply_fade")?;
    let before = state
        .audio_state()
        .and_then(|a| a.selected_region_params())
        .ok_or_else(|| "no selected region for project smoke".to_string())?;
    let saved_profile = state.profile().unwrap_or(ProfileId::Daw);
    let text = kss_app::project::project_to_json_string(state)?;
    let mut fresh = ShellState::new(saved_profile)?;
    let report = fresh.load_project_str(&text, None)?;
    let after = fresh
        .audio_state()
        .and_then(|a| a.selected_region_params())
        .ok_or_else(|| "no selected region after project load".to_string())?;
    if before != after {
        return Err(format!(
            "project round-trip changed region params: {before:?} -> {after:?}"
        ));
    }
    fresh.execute_command("audio.trim_end")?;
    fresh.execute_command("audio.undo")?;
    let undone = fresh
        .audio_state()
        .and_then(|a| a.selected_region_params())
        .ok_or_else(|| "no selected region after undo".to_string())?;
    if undone != after {
        return Err("undo after project load did not restore region params".into());
    }

    println!(
        "[kss-smoke] project round-trip ok ({}) media={} region_length={}",
        report.summary(),
        report.media_count,
        after.length_samples
    );
    Ok(())
}

/// プロジェクト JSON 往復（Score プロファイル）: 保存 → 読込 → 音符数保持と
/// 読込後の編集＋Undo を確認する。
fn run_score_project_smoke(state: &mut ShellState) -> Result<(), String> {
    let notes_before = state
        .score_state()
        .map(|s| s.score().note_count())
        .ok_or_else(|| "score editor not initialized".to_string())?;
    let text = kss_app::project::project_to_json_string(state)?;
    let mut fresh = ShellState::new(ProfileId::Score)?;
    let report = fresh.load_project_str(&text, None)?;
    let notes_after = fresh
        .score_state()
        .map(|s| s.score().note_count())
        .ok_or_else(|| "score editor missing after project load".to_string())?;
    if notes_before != notes_after {
        return Err(format!(
            "score project round-trip changed note count: {notes_before} -> {notes_after}"
        ));
    }
    let score = fresh
        .score_state_mut()
        .ok_or_else(|| "score editor not initialized".to_string())?;
    score.set_input_duration(NoteType::Quarter, 0);
    score.insert_pitch(Step::C, 4, None)?;
    score.undo()?;
    if fresh.score_state().map(|s| s.score().note_count()) != Some(notes_after) {
        return Err("undo after score project load did not restore note count".into());
    }
    println!(
        "[kss-smoke] score project round-trip ok ({}) notes={notes_after}",
        report.summary()
    );
    Ok(())
}

fn main() {
    let cli = match parse_cli() {
        Ok(cli) => cli,
        Err(e) => {
            eprintln!("[kss] {e}");
            std::process::exit(2);
        }
    };
    if cli.version {
        println!(
            "{} {} ({})",
            kss_core::APP_NAME,
            env!("CARGO_PKG_VERSION"),
            kss_core::STACK_VERSIONS
        );
        return;
    }
    if cli.smoke {
        std::process::exit(run_smoke(cli.profile));
    }

    // Linux では Wayland 必須。WAYLAND_DISPLAY が無い環境では（x11 feature を
    // 有効化しないため）X11 へのフォールバックは行わず、理由を表示して終了する。
    #[cfg(target_os = "linux")]
    {
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
        if !wayland {
            eprintln!(
                "[kss] WAYLAND_DISPLAY が未設定のため終了します。このアプリは Linux で Wayland を必須とします（X11 フォールバックなし）。"
            );
            std::process::exit(2);
        }
    }

    let started = Instant::now();
    let profile = cli.profile;

    #[cfg(target_os = "linux")]
    let app = gpui_platform::linux(gpui::WindowingModes::WAYLAND);
    #[cfg(windows)]
    let app = gpui_platform::application();
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    let app = gpui::Application::new();

    app.run(move |cx| {
        gpui_component::init(cx);
        // UI 書体（OFL: Instrument Sans / IBM Plex Sans JP / JetBrains Mono）を
        // 全プロファイルで登録する。失敗しても起動は続行し、primitives 側の
        // フォールバック（Noto Sans CJK JP 等）で描画する（panic しない）。
        match kss_ui::register_ui_fonts(cx) {
            Ok(true) => eprintln!("[kss] UI fonts registered"),
            Ok(false) => eprintln!("[kss] UI fonts not fully registered; fallback fonts enabled"),
            Err(e) => eprintln!("[kss] UI font registration failed ({e}); fallback fonts enabled"),
        }
        kss_app::ui::apply_component_theme(cx, ThemeRef::DARK);
        // Bravura (OFL) フォントを GPUI テキストシステムへ登録する。
        // 譜面資産は Score プロファイルの初期化時にのみロードする原則に合わせ、
        // Score プロファイルでのみ登録する。失敗しても起動は続行し、
        // Canvas は矩形フォールバックで描く（panic しない）。
        if profile == ProfileId::Score {
            match kss_container_score::register_bravura_font(cx) {
                Ok(true) => eprintln!("[kss] Bravura font registered"),
                Ok(false) => {
                    eprintln!("[kss] Bravura font not registered; notehead fallback enabled")
                }
                Err(e) => eprintln!(
                    "[kss] Bravura font registration failed ({e}); notehead fallback enabled"
                ),
            }
        }
        kss_app::ui::bind_shortcuts(cx);
        cx.activate(true);

        let mut shell_state = match ShellState::new(profile) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("[kss] failed to initialize shell state: {e}");
                cx.quit();
                return;
            }
        };
        // 自動保存を有効化し、前回の自動保存があれば復旧する（起動時復旧）。
        // 復旧に失敗しても初期状態で起動を続ける（編集中の状態は壊さない）。
        if let Some(path) = shell_state.enable_default_autosave() {
            eprintln!("[kss] autosave: {}", path.display());
        }
        match shell_state.recover_autosave_if_present() {
            Ok(Some(report)) => {
                eprintln!("[kss] autosave recovered ({})", report.summary());
            }
            Ok(None) => {}
            Err(e) => {
                eprintln!("[kss] autosave recovery failed; starting fresh ({e})");
            }
        }
        // 実時間オーディオ出力（cpal 既定デバイス、無ければ Null）。
        // KSS_AUDIO_OUTPUT=off の場合は接続せずバッファプレビューで動く。
        let output_env = std::env::var("KSS_AUDIO_OUTPUT").unwrap_or_default();
        if !output_env.eq_ignore_ascii_case("off") {
            shell_state.attach_audio_output(kss_audio_output::RealTimeOutput::try_new_default());
            if let Some(kind) = shell_state.audio_output_kind() {
                eprintln!("[kss] audio output: {}", kind.label());
            }
            // 外部 MIDI キーボード入力（任意）。不在・失敗でも起動を継続する。
            let midi_status = shell_state.try_start_midi_input();
            eprintln!("[kss] midi input: {midi_status}");
        }
        let state: SharedState = Rc::new(RefCell::new(shell_state));

        let mut window_size = size(px(1200.0), px(800.0));
        if let Some(display) = cx.primary_display() {
            let display_size = display.bounds().size;
            window_size.width = window_size.width.min(display_size.width * 0.85);
            window_size.height = window_size.height.min(display_size.height * 0.85);
        }
        let bounds = Bounds::centered(None, window_size, cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(800.0), px(600.0))),
            ..Default::default()
        };

        let opening = cx.open_window(options, move |window, cx| {
            cx.new(|cx| {
                let shell = cx.new(|cx| ShellView::new(state.clone(), window, cx));
                gpui_component::Root::new(shell, window, cx)
            })
        });

        cx.spawn(async move |cx| match opening.await {
            Ok(handle) => {
                let _ = handle.update(cx, |_, window, cx| {
                    window.activate_window();
                    eprintln!(
                        "[kss] window opened in {:?}; compositor={} scale_factor={:?} profile={}",
                        started.elapsed(),
                        cx.compositor_name(),
                        window.scale_factor(),
                        profile.as_str()
                    );
                    cx.on_release(|_, cx| cx.quit()).detach();
                });
            }
            Err(error) => {
                eprintln!("[kss] failed to open window: {error:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}
