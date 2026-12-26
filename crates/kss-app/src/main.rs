//! Kernel Sound Studio — GPUI シェル（T5）。
//!
//! `gpui=0.3.0` + `gpui-component=1.1.0`（固定）の DockArea シェルに、
//! マニフェスト駆動プロファイル（DAW/Score/Retro）と
//! 音声編集コンテナを載せる。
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
use kss_container_api::ProfileId;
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
            let value = args
                .get(i)
                .ok_or_else(|| "--profile requires a value (daw|score|retro)".to_string())?;
            cli.profile = ProfileId::parse(value)
                .ok_or_else(|| format!("unknown profile: {value} (expected daw|score|retro)"))?;
        } else if let Some(value) = arg.strip_prefix("--profile=") {
            cli.profile = ProfileId::parse(value)
                .ok_or_else(|| format!("unknown profile: {value} (expected daw|score|retro)"))?;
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
    println!(
        "[kss-smoke] profile={} initialized=[{}] assets=[{}]",
        profile.as_str(),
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
    if state.daw_state().is_some()
        && let Err(e) = run_daw_smoke(&mut state)
    {
        eprintln!("[kss-smoke] daw failed ({e})");
        return 1;
    }
    let elapsed = started.elapsed();
    match peak_rss_kib() {
        Some(kib) => println!("[kss-smoke] startup+smoke elapsed={elapsed:?} peak_rss={kib} KiB"),
        None => println!("[kss-smoke] startup+smoke elapsed={elapsed:?} peak_rss=n/a"),
    }
    0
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

    state.execute_command("daw.toggle_bit_reduction")?;
    let bit_on = state
        .daw_state()
        .and_then(|d| d.bit_reduction())
        .ok_or_else(|| "daw.toggle_bit_reduction did not enable FX".to_string())?;
    if bit_on.bit_depth != 8 || bit_on.target_sample_rate != 24_000 {
        return Err(format!("unexpected bit reduction params: {bit_on:?}"));
    }
    state.execute_command("daw.toggle_bit_reduction")?;
    if state.daw_state().and_then(|d| d.bit_reduction()).is_some() {
        return Err("daw.toggle_bit_reduction did not disable FX".into());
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
        kss_app::ui::bind_shortcuts(cx);
        cx.activate(true);

        let state: SharedState = Rc::new(RefCell::new(match ShellState::new(profile) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("[kss] failed to initialize shell state: {e}");
                cx.quit();
                return;
            }
        }));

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
