//! GPUI シェル（DockArea + パネル）。
//!
//! レイアウトは `kss-container-api` のマニフェスト（パネル寄与）が
//! 駆動する: アクティブなプロファイルのパネルだけが構築され、
//! 不要なコンテナのパネルは作られない。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt, App, AppContext as _, Bounds, Context, Entity, EventEmitter,
    FocusHandle, Focusable, InteractiveElement as _, IntoElement, ParentElement as _, PathBuilder,
    Render, ScrollHandle, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, canvas,
    div, fill, point, prelude::FluentBuilder as _, px, relative, rgb, size,
};
use gpui_component::WindowExt as _;
use gpui_component::dock::{
    BasePanel, DockArea, DockLayout, DockPlacement, DockSkin, Panel, PanelEvent, panel_handle,
};
use gpui_component::input::{Input, InputEvent, InputState};
use kss_container_api::{PanelSlot, ProfileId, ThemeRef};
use kss_container_daw::{
    PianoRollViewport, PluginId, PluginParameterInfo, PluginProgramsInfo, layout_notes,
    layout_timeline,
};
use kss_container_score::{
    KeyModifiers, ScoreCanvasData, lyric_input_value, new_lyric_input, paint_score_canvas,
};
use kss_score_model::{Accidental, NoteType, Step};
use kss_ui::{
    BannerKind, DEFAULT_SAMPLE_RATE, FONT_MONO, FONT_UI, IconKind, TextKind, ThemeTokens, badge,
    banner, compact_icon_tool_button, compact_tool_button, compact_tool_button_disabled,
    compact_tool_button_dyn, dimensions, display_font, empty_state, error_card, icon_tool_button,
    key_colors, mix_color, mono_font, primary_icon_tool_button, progress_bar, text_label,
    tool_button, ui_font, ui_font_weight,
};

use crate::ShellState;
use crate::mad_ui::MadPanel;

gpui::actions!(
    kss_shell,
    [
        PlayPause,
        StopPlayback,
        UndoEdit,
        RedoEdit,
        TrimEnd,
        ApplyFade
    ]
);

gpui::actions!(
    kss_score,
    [
        ScoreCopyNote,
        ScorePasteNote,
        ScoreDeleteNote,
        ScoreAddMeasure,
        ScoreRemoveMeasure,
        ScorePrevPage,
        ScoreNextPage,
        ScoreFollowPlayback,
        ScoreNudgeLeft,
        ScoreNudgeRight
    ]
);

/// コンテナマニフェストのコマンド／ショートカットを GPUI へ束ねる。
/// キー文字列の対応はコントラクト側（例: `"ctrl+z"`）、
/// 実際の割当はここで行う。
pub fn bind_shortcuts(cx: &mut App) {
    cx.bind_keys([
        gpui::KeyBinding::new("space", PlayPause, None),
        gpui::KeyBinding::new("ctrl-space", StopPlayback, None),
        gpui::KeyBinding::new("ctrl-z", UndoEdit, None),
        gpui::KeyBinding::new("ctrl-shift-z", RedoEdit, None),
        gpui::KeyBinding::new("ctrl-c", ScoreCopyNote, None),
        gpui::KeyBinding::new("ctrl-v", ScorePasteNote, None),
        gpui::KeyBinding::new("delete", ScoreDeleteNote, None),
        gpui::KeyBinding::new("pageup", ScorePrevPage, None),
        gpui::KeyBinding::new("pagedown", ScoreNextPage, None),
        gpui::KeyBinding::new("alt-left", ScoreNudgeLeft, None),
        gpui::KeyBinding::new("alt-right", ScoreNudgeRight, None),
    ]);
}

/// サンプル位置を `mm:ss.cc`（48,000Hz 基準、小数 2 桁）へ整形する。
pub fn format_timecode(position: i64, sample_rate: u32) -> String {
    let sr = sample_rate.max(1) as f64;
    let cents = ((position.max(0) as f64 / sr) * 100.0).round() as i64;
    let minutes = cents / 6000;
    let seconds = (cents % 6000) / 100;
    let frac = cents % 100;
    format!("{minutes:02}:{seconds:02}.{frac:02}")
}

/// サンプル数を 3 桁区切りで表す（例: 512,400 samples）。
pub fn format_samples(samples: i64) -> String {
    let negative = samples < 0;
    let digits = samples.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if negative { format!("-{out}") } else { out }
}

/// A Quiet Console のトークンを gpui-component の DockArea 配色へ反映する。
/// フォント登録に失敗した環境では `.SystemUIFont` を維持しフォールバックする。
pub fn apply_component_theme(cx: &mut App, theme: ThemeRef) {
    let tokens = ThemeTokens::for_theme(theme);
    let mode = if theme == ThemeRef::LIGHT {
        gpui_component::ThemeMode::Light
    } else {
        gpui_component::ThemeMode::Dark
    };
    gpui_component::Theme::change(mode, None, cx);
    let fonts_ok = {
        let names = cx.text_system().all_font_names();
        names.iter().any(|n| n == FONT_UI)
    };
    gpui_component::Theme::update(cx, |t| {
        t.background = rgb(tokens.background).into();
        t.foreground = rgb(tokens.text).into();
        t.border = rgb(tokens.border).into();
        t.muted = rgb(tokens.surface_alt).into();
        t.muted_foreground = rgb(tokens.text_muted).into();
        t.accent = rgb(tokens.accent_soft).into();
        t.accent_foreground = rgb(tokens.accent).into();
        t.primary = rgb(tokens.accent).into();
        t.primary_foreground = rgb(tokens.on_accent).into();
        t.primary_hover = rgb(tokens.accent).into();
        t.primary_active = rgb(tokens.accent).into();
        t.tab = rgb(tokens.surface).into();
        t.tab_active = rgb(tokens.accent_soft).into();
        t.tab_active_foreground = rgb(tokens.accent).into();
        t.tab_bar = rgb(tokens.surface).into();
        t.tab_foreground = rgb(tokens.text_muted).into();
        t.selection = rgb(tokens.accent_soft).into();
        t.ring = rgb(tokens.accent).into();
        t.danger = rgb(tokens.danger).into();
        t.warning = rgb(tokens.warn).into();
        t.success = rgb(tokens.success).into();
        t.info = rgb(tokens.info).into();
        t.colors.list = rgb(tokens.surface).into();
        t.list_hover = rgb(tokens.surface_alt).into();
        t.list_active = rgb(tokens.accent_soft).into();
        t.list_active_border = rgb(tokens.accent).into();
        t.button = rgb(tokens.surface_alt).into();
        t.button_hover = rgb(tokens.surface).into();
        t.button_active = rgb(tokens.accent_soft).into();
        t.button_foreground = rgb(tokens.text).into();
        t.radius = px(tokens.radius);
        t.radius_lg = px(tokens.radius_panel);
        if fonts_ok {
            t.font_family = FONT_UI.into();
            t.mono_font_family = FONT_MONO.into();
        }
    });
}

/// シェル状態の共有ハンドル（パネルとシェルで共有）。
pub type SharedState = Rc<RefCell<ShellState>>;

/// 譜面 Canvas の直近描画領域（x, y, w, h）の共有ハンドル。
type CanvasBounds = Rc<RefCell<Option<(f64, f64, f64, f64)>>>;

/// 実行結果ラベルを出す共通のクリック処理ヘルパーは各パネルで
/// `weak.update` を使う（パネル自身の再描画のため）。
macro_rules! command_click {
    ($state:expr, $weak:expr, $command:expr) => {{
        let state = $state.clone();
        let weak = $weak.clone();
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            let _ = state.borrow_mut().execute_command($command);
            let _ = weak.update(cx, |_, cx| cx.notify());
        }
    }};
}

/// DAW タイムライン/ミキサー用: `DawState` を直接操作し、未保存通知と再描画を行う。
macro_rules! daw_action_click {
    ($state:expr, $weak:expr, $message:expr, |$daw:ident| $body:expr) => {{
        let state = $state.clone();
        let weak = $weak.clone();
        let message = $message.clone();
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            let result: std::result::Result<String, String> = {
                let mut guard = state.borrow_mut();
                let result = {
                    if let Some(daw) = guard.daw_state_mut() {
                        (|daw: &mut kss_container_daw::DawState| -> std::result::Result<String, String> {
                            let $daw = daw;
                            $body
                        })(daw)
                    } else {
                        Err("DAW コンテナが初期化されていません".to_string())
                    }
                };
                if result.is_ok() {
                    guard.notify_daw_edit();
                }
                result
            };
            *message.borrow_mut() = match result {
                Ok(s) => s,
                Err(e) => format!("操作できませんでした: {e}"),
            };
            let _ = weak.update(cx, |_, cx| cx.notify());
        }
    }};
}

/// 譜面パネル用: 状態の `ScoreEditorState` を直接操作して再描画する。
macro_rules! score_click {
    ($state:expr, $weak:expr, |$score:ident| $body:expr) => {{
        let state = $state.clone();
        let weak = $weak.clone();
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            {
                let mut guard = state.borrow_mut();
                if let Some($score) = guard.score_state_mut() {
                    let _ = $body;
                }
                guard.note_edit(Instant::now());
            }
            let _ = weak.update(cx, |_, cx| cx.notify());
        }
    }};
}

/// 譜面パネルのキーボードアクション用（歌詞 IME 中は編集アクションを無効化する）。
macro_rules! score_action {
    ($state:expr, $weak:expr, $act:ty, |$score:ident| $body:expr) => {{
        let state = $state.clone();
        let weak = $weak.clone();
        move |_: &$act, _window: &mut Window, cx: &mut App| {
            {
                let mut guard = state.borrow_mut();
                if let Some($score) = guard.score_state_mut()
                    && $score.lyric_input().is_none()
                {
                    let _ = $body;
                }
                guard.note_edit(Instant::now());
            }
            let _ = weak.update(cx, |_, cx| cx.notify());
        }
    }};
}

/// Canvas の直近描画領域（prepaint で更新）とウィンドウ座標からページ座標を求める。
fn score_page_point(
    state: &SharedState,
    canvas_bounds: &CanvasBounds,
    window_x: f64,
    window_y: f64,
) -> Option<(f64, f64)> {
    let (bx, by, bw, bh) = (*canvas_bounds.borrow())?;
    let guard = state.borrow();
    let score = guard.score_state()?;
    let transform = score.view().transform(bx, by, bw, bh, score.layout());
    Some(transform.from_canvas(window_x, window_y))
}

/// ダイアログの初期ディレクトリ（作業ディレクトリ）。
fn dialog_dir() -> std::path::PathBuf {
    std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."))
}

/// OS ファイル選択ダイアログ（GPUI プラットフォーム標準: Linux は portal、
/// Windows はネイティブ）を開き、選ばれたファイルへ適用するクリック処理。
/// キャンセル・ダイアログ失敗・適用失敗はすべてメッセージに残し、
/// 現在の編集状態は変更しない（適用側の検証が失敗時は無変更であること）。
macro_rules! open_file_click {
    ($state:expr, $weak:expr, $message:expr, $prompt:expr, $apply:expr) => {{
        let state = $state.clone();
        let weak = $weak.clone();
        let message = $message.clone();
        let apply: std::rc::Rc<
            dyn Fn(&mut ShellState, &std::path::Path) -> Result<String, String>,
        > = std::rc::Rc::new($apply);
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some($prompt.into()),
            });
            let state = state.clone();
            let message = message.clone();
            let weak = weak.clone();
            let apply = apply.clone();
            cx.spawn(async move |cx| {
                let msg = match rx.await {
                    Ok(Ok(Some(paths))) if !paths.is_empty() => {
                        let path = paths[0].clone();
                        let mut guard = state.borrow_mut();
                        match apply(&mut guard, &path) {
                            Ok(s) => s,
                            Err(e) => {
                                format!("開けませんでした（現在の編集は保持されています）: {e}")
                            }
                        }
                    }
                    Ok(Ok(_)) => "キャンセルしました".into(),
                    Ok(Err(e)) => format!("ファイルダイアログを開けませんでした: {e}"),
                    Err(_) => "ファイルダイアログが閉じられました".into(),
                };
                *message.borrow_mut() = msg;
                let _ = weak.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
    }};
}

/// OS 選択ダイアログで VST3 バンドル/内部 .so を選び、正規化してパス欄へ反映＋ロードする。
macro_rules! open_vst3_click {
    ($state:expr, $weak:expr, $message:expr, $sync:expr, $busy:expr, $prompt:expr) => {{
        let state = $state.clone();
        let weak = $weak.clone();
        let message = $message.clone();
        let sync = $sync.clone();
        let busy = $busy.clone();
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            busy.set(true);
            let _ = weak.update(cx, |_, cx| cx.notify());
            let busy_spawn = busy.clone();
            let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
                files: true,
                directories: true,
                multiple: false,
                prompt: Some($prompt.into()),
            });
            let state = state.clone();
            let message = message.clone();
            let weak = weak.clone();
            let sync = sync.clone();
            cx.spawn(async move |cx| {
                let msg = match rx.await {
                    Ok(Ok(Some(paths))) if !paths.is_empty() => {
                        let selected = crate::normalize_vst3_selection(&paths[0]);
                        let mut guard = state.borrow_mut();
                        guard.set_vst3_plugin_path(selected.to_string_lossy().into_owned());
                        sync.set(true);
                        match guard.execute_command("daw.insert_vst3_plugin") {
                            Ok(s) => s,
                            Err(e) => format!("エラー: {e}"),
                        }
                    }
                    Ok(Ok(_)) => "VST3 選択をキャンセルしました".into(),
                    Ok(Err(e)) => {
                        format!("エラー: VST3 選択ダイアログを開けませんでした: {e}")
                    }
                    Err(_) => "エラー: VST3 選択ダイアログが閉じられました".into(),
                };
                *message.borrow_mut() = msg;
                busy_spawn.set(false);
                let _ = weak.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
    }};
}

/// OS 保存ダイアログを開き、選ばれた保存先へ適用するクリック処理。
macro_rules! save_file_click {
    ($state:expr, $weak:expr, $message:expr, $suggested:expr, $apply:expr) => {{
        let state = $state.clone();
        let weak = $weak.clone();
        let message = $message.clone();
        let apply: std::rc::Rc<
            dyn Fn(&mut ShellState, &std::path::Path) -> Result<String, String>,
        > = std::rc::Rc::new($apply);
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            let rx = cx.prompt_for_new_path(&dialog_dir(), Some($suggested));
            let state = state.clone();
            let message = message.clone();
            let weak = weak.clone();
            let apply = apply.clone();
            cx.spawn(async move |cx| {
                let msg = match rx.await {
                    Ok(Ok(Some(path))) => {
                        let mut guard = state.borrow_mut();
                        match apply(&mut guard, &path) {
                            Ok(s) => s,
                            Err(e) => {
                                format!("保存できませんでした（既存ファイルは保持されています）: {e}")
                            }
                        }
                    }
                    Ok(Ok(None)) => "キャンセルしました".into(),
                    Ok(Err(e)) => format!("ファイルダイアログを開けませんでした: {e}"),
                    Err(_) => "ファイルダイアログが閉じられました".into(),
                };
                *message.borrow_mut() = msg;
                let _ = weak.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
    }};
}

/// 波形パネル。
pub struct AudioWaveformPanel {
    state: SharedState,
    message: Rc<RefCell<String>>,
    focus_handle: FocusHandle,
}

impl AudioWaveformPanel {
    fn new(state: SharedState, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            state,
            message: Rc::new(RefCell::new(String::new())),
            focus_handle: cx.focus_handle(),
        }
    }

    fn waveform(&self, tokens: &ThemeTokens) -> impl IntoElement {
        // 表示状態は描画前に短く借りて取り出す（Canvas クロージャへ所有移動）。
        let (peaks, playhead_frac, sel_range) = {
            let mut guard = self.state.borrow_mut();
            let peaks = guard
                .audio_state_mut()
                .map(|audio| audio.waveform_peaks(256))
                .unwrap_or_default();
            let transport = guard.host().transport();
            let params = guard.audio_state().and_then(|a| a.selected_region_params());
            let selection = guard.host().selection();
            let (playhead, sel) = match params {
                Some(p) if p.length_samples > 0 => {
                    let start = p.start_sample;
                    let len = p.length_samples as i64;
                    let frac = |pos: i64| -> f32 {
                        (((pos - start) as f64) / len as f64).clamp(0.0, 1.0) as f32
                    };
                    let sel = selection.range.map(|(s, e)| (frac(s.get()), frac(e.get())));
                    (frac(transport.position.get()), sel)
                }
                _ => (0.0, None),
            };
            (peaks, playhead, sel)
        };
        let (accent, muted, playhead_color, surface) = (
            tokens.accent,
            tokens.text_muted,
            tokens.playhead,
            tokens.surface_alt,
        );
        div().w_full().h(px(220.0)).child(
            canvas(
                move |_bounds, _window, _cx| {
                    (
                        peaks,
                        playhead_frac,
                        sel_range,
                        accent,
                        muted,
                        playhead_color,
                        surface,
                    )
                },
                move |bounds, state, window, _cx| {
                    let (peaks, playhead_frac, sel_range, accent, muted, playhead_color, surface) =
                        state.clone();
                    window.paint_quad(fill(bounds, rgb(surface)));
                    let mid = bounds.center().y;
                    let amp = bounds.size.height * 0.42;
                    let n = peaks.len().max(1);
                    let col_w = (bounds.size.width / n as f32).max(px(1.0));
                    for (i, peak) in peaks.iter().enumerate() {
                        let frac = i as f32 / n as f32;
                        let in_sel = sel_range
                            .map(|(s, e)| frac >= s && frac <= e)
                            .unwrap_or(true);
                        let color = if in_sel { accent } else { muted };
                        let x = bounds.left() + col_w * i as f32;
                        let top = mid - peak.max * amp;
                        let bottom = mid - peak.min * amp;
                        let height = (bottom - top).max(px(1.0));
                        window.paint_quad(fill(
                            Bounds {
                                origin: point(x, top),
                                size: size(col_w * 0.7, height),
                            },
                            rgb(color),
                        ));
                    }
                    // 再生位置の縦線。
                    let x = bounds.left() + bounds.size.width * playhead_frac;
                    window.paint_quad(fill(
                        Bounds {
                            origin: point(x, bounds.top()),
                            size: size(px(2.0), bounds.size.height),
                        },
                        rgb(playhead_color),
                    ));
                    let _ = mid;
                },
            )
            .size_full(),
        )
    }
}

impl EventEmitter<PanelEvent> for AudioWaveformPanel {}

impl Focusable for AudioWaveformPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for AudioWaveformPanel {
    fn panel_name(&self) -> &'static str {
        "AudioWaveformPanel"
    }
}

impl Panel for AudioWaveformPanel {
    fn tab_name(&self, _cx: &App) -> Option<gpui::SharedString> {
        Some("音声編集".into())
    }
    fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        "音声編集"
    }
}

impl Render for AudioWaveformPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (tokens, status) = {
            let guard = self.state.borrow();
            let tokens = ThemeTokens::for_theme(guard.theme());
            let status = match guard.audio_state() {
                Some(audio) => match audio.selected_region_params() {
                    Some(p) => format!(
                        "offset {} / length {} / fade {}/{} samples（非破壊）",
                        p.offset_samples, p.length_samples, p.fade_in_samples, p.fade_out_samples
                    ),
                    None => "リージョン未選択".to_string(),
                },
                None => "音声編集コンテナ未初期化".to_string(),
            };
            (tokens, status)
        };
        let weak = cx.weak_entity();
        let state = self.state.clone();
        div()
            .id("audio-waveform-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(tokens.surface))
            .font(ui_font())
            .text_color(rgb(tokens.text))
            .child(
                div()
                    .p(px(tokens.spacing_md))
                    .flex()
                    .flex_col()
                    .gap(px(tokens.spacing_sm))
                    .child(
                        div()
                            .w_full()
                            .rounded(px(tokens.radius_panel))
                            .border_1()
                            .border_color(rgb(tokens.border))
                            .overflow_hidden()
                            .child(self.waveform(&tokens)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(tokens.spacing_sm))
                            .child(compact_tool_button(
                                "audio-play",
                                "再生",
                                &tokens,
                                false,
                                command_click!(state, weak, "transport.play"),
                            ))
                            .child(compact_tool_button(
                                "audio-stop",
                                "停止",
                                &tokens,
                                false,
                                command_click!(state, weak, "transport.stop"),
                            ))
                            .child(compact_tool_button(
                                "audio-undo",
                                "元に戻す",
                                &tokens,
                                false,
                                command_click!(state, weak, "audio.undo"),
                            ))
                            .child(compact_tool_button(
                                "audio-redo",
                                "やり直し",
                                &tokens,
                                false,
                                command_click!(state, weak, "audio.redo"),
                            ))
                            .child(compact_tool_button(
                                "audio-trim",
                                "末尾トリム",
                                &tokens,
                                false,
                                command_click!(state, weak, "audio.trim_end"),
                            ))
                            .child(compact_tool_button(
                                "audio-fade",
                                "フェード100ms",
                                &tokens,
                                false,
                                command_click!(state, weak, "audio.apply_fade"),
                            )),
                    ),
            )
            .child(
                div()
                    .px(px(tokens.spacing_md))
                    .pb(px(tokens.spacing_sm))
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(tokens.spacing_xs))
                    .child(compact_tool_button(
                        "audio-open-wav",
                        "WAVを開く",
                        &tokens,
                        false,
                        open_file_click!(
                            state,
                            weak,
                            self.message.clone(),
                            "WAVファイルを開く",
                            |s: &mut ShellState, p: &std::path::Path| s.open_wav_file(p)
                        ),
                    ))
                    .child(compact_tool_button(
                        "audio-export-wav",
                        "WAVを書出",
                        &tokens,
                        false,
                        save_file_click!(
                            state,
                            weak,
                            self.message.clone(),
                            "output.wav",
                            |s: &mut ShellState, p: &std::path::Path| s.export_wav_file(p)
                        ),
                    ))
                    .child(compact_tool_button(
                        "project-save",
                        "プロジェクト保存",
                        &tokens,
                        false,
                        save_file_click!(
                            state,
                            weak,
                            self.message.clone(),
                            "untitled.kssproj",
                            |s: &mut ShellState, p: &std::path::Path| s
                                .save_project_file(p)
                                .map(|_| format!("プロジェクトを保存しました: {}", p.display()))
                        ),
                    ))
                    .child(compact_tool_button(
                        "project-open",
                        "プロジェクトを開く",
                        &tokens,
                        false,
                        open_file_click!(
                            state,
                            weak,
                            self.message.clone(),
                            "プロジェクトファイルを開く",
                            |s: &mut ShellState, p: &std::path::Path| s
                                .load_project_file(p)
                                .map(|r| r.summary())
                        ),
                    )),
            )
            .child(
                div()
                    .px(px(tokens.spacing_md))
                    .pb(px(tokens.spacing_sm))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(text_label(status, &tokens, TextKind::Muted))
                    .when(!self.message.borrow().is_empty(), |this| {
                        this.child(text_label(
                            self.message.borrow().clone(),
                            &tokens,
                            TextKind::Muted,
                        ))
                    }),
            )
    }
}

/// リージョン・インスペクタパネル（右ドック）。
pub struct AudioInspectorPanel {
    state: SharedState,
    focus_handle: FocusHandle,
}

impl AudioInspectorPanel {
    fn new(state: SharedState, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            state,
            focus_handle: cx.focus_handle(),
        }
    }
}

impl EventEmitter<PanelEvent> for AudioInspectorPanel {}

impl Focusable for AudioInspectorPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for AudioInspectorPanel {
    fn panel_name(&self) -> &'static str {
        "AudioInspectorPanel"
    }
}

impl Panel for AudioInspectorPanel {
    fn tab_name(&self, _cx: &App) -> Option<gpui::SharedString> {
        Some("リージョン".into())
    }
    fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        "リージョン"
    }
}

impl Render for AudioInspectorPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (tokens, region, selection, error, playing) = {
            let guard = self.state.borrow();
            let tokens = ThemeTokens::for_theme(guard.theme());
            let transport = guard.host().transport();
            let selection = guard.host().selection().range;
            let region = guard
                .audio_state()
                .and_then(|audio| audio.selected_region_params())
                .map(|p| {
                    (
                        p.start_sample,
                        p.offset_samples,
                        p.length_samples,
                        p.fade_in_samples,
                        p.fade_out_samples,
                    )
                });
            let error = guard
                .audio_state()
                .and_then(|audio| audio.last_error().map(str::to_string));
            (tokens, region, selection, error, transport.playing)
        };
        let weak = cx.weak_entity();
        let state = self.state.clone();
        let info_row = |label: &'static str, value: String| {
            div()
                .w_full()
                .h(px(21.0))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(tokens.spacing_sm))
                .child(text_label(label, &tokens, TextKind::Muted))
                .child(
                    div()
                        .flex_none()
                        .font(mono_font())
                        .text_size(px(tokens.font_size_sm))
                        .text_color(rgb(tokens.text))
                        .child(value),
                )
        };
        let body = if let Some((start, offset, length, fade_in, fade_out)) = region {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(tokens.spacing_sm))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .font(ui_font_weight(600.0))
                                        .text_size(px(tokens.font_size))
                                        .text_color(rgb(tokens.text))
                                        .child("選択リージョン"),
                                )
                                .child(
                                    div()
                                        .h(px(22.0))
                                        .px(px(tokens.spacing_sm))
                                        .flex()
                                        .items_center()
                                        .rounded(px(tokens.radius))
                                        .bg(rgb(tokens.accent_soft))
                                        .border_1()
                                        .border_color(rgb(tokens.accent))
                                        .font(ui_font_weight(600.0))
                                        .text_size(px(tokens.font_size_sm))
                                        .text_color(rgb(tokens.accent))
                                        .child(if playing { "再生中" } else { "選択中" }),
                                ),
                        )
                        .child(info_row(
                            "オフセット",
                            format!("{} samples", format_samples(offset as i64)),
                        ))
                        .child(info_row(
                            "長さ",
                            format!("{} samples", format_samples(length as i64)),
                        ))
                        .child(info_row(
                            "フェード",
                            format!(
                                "{} / {}",
                                format_samples(fade_in as i64),
                                format_samples(fade_out as i64)
                            ),
                        ))
                        .child(info_row(
                            "開始位置",
                            format!("{} samples", format_samples(start)),
                        )),
                )
                .child(div().w_full().h(px(1.0)).bg(rgb(tokens.border)))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(tokens.spacing_xs))
                        .child(compact_tool_button(
                            "insp-trim",
                            "末尾トリム",
                            &tokens,
                            false,
                            command_click!(state, weak, "audio.trim_end"),
                        ))
                        .child(compact_tool_button(
                            "insp-fade",
                            "フェード100ms",
                            &tokens,
                            false,
                            command_click!(state, weak, "audio.apply_fade"),
                        )),
                )
        } else {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(tokens.spacing_md))
                .child(empty_state(
                    "リージョン未選択",
                    if selection.is_some() {
                        "選択範囲はありますが、音声リージョンが選択されていません。"
                    } else {
                        "タイムラインまたは音声編集でリージョンを選択してください。"
                    },
                    &tokens,
                ))
        };
        div()
            .id("audio-inspector-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(tokens.surface))
            .font(ui_font())
            .text_color(rgb(tokens.text))
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_hidden()
                    .p(px(tokens.spacing_md))
                    .flex()
                    .flex_col()
                    .gap(px(tokens.spacing_sm))
                    .when_some(error, |this, err| {
                        this.child(error_card("音声編集", err, &tokens, None))
                    })
                    .child(body),
            )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScoreUiMode {
    Input,
    Edit,
    Part,
}

/// 譜面パネル（GPUI ネイティブ Canvas + 編集ツールバー + 歌詞 IME 入力）。
///
/// 描画は `kss-container-score::paint_score_canvas` に委譲し、
/// レイアウト（`kss-score-layout`）はヘッドレス側で決定済み。
pub struct ScoreViewPanel {
    state: SharedState,
    lyric_input: Entity<InputState>,
    /// パート名の編集欄（「名前適用」でアクティブパートへ反映）。
    part_name_input: Entity<InputState>,
    /// パート略称の編集欄（空なら略称なし）。
    part_abbr_input: Entity<InputState>,
    message: Rc<RefCell<String>>,
    focus_handle: FocusHandle,
    /// Canvas の直近描画領域（x, y, w, h）。マウス座標変換に使う。
    canvas_bounds: CanvasBounds,
    /// 音符ドラッグ中か。
    dragging: Rc<RefCell<bool>>,
    /// 矩形選択の開始ページ座標（空き場所ドラッグ時）。
    rect_drag: Rc<RefCell<Option<(f64, f64)>>>,
    /// 上部コマンドバーのモード（入力 / 編集 / パート）。再描画・プロファイル切替で保持。
    mode: Rc<Cell<ScoreUiMode>>,
    /// ファイルメニュー（MusicXML / プロジェクト）の開閉状態。
    file_menu_open: Rc<Cell<bool>>,
    /// パート一覧のスクロール位置（キーボード選択の追従用）。
    part_scroll: ScrollHandle,
}

impl ScoreViewPanel {
    fn new(state: SharedState, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let lyric_input = new_lyric_input(window, cx);
        let part_name_input = cx.new(|cx| InputState::new(window, cx).placeholder("パート名"));
        let part_abbr_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("略称（空欄=なし）"));
        cx.subscribe_in(
            &lyric_input,
            window,
            |this, input, event, window, cx| match event {
                InputEvent::Change => {
                    let value = lyric_input_value(input, cx);
                    let mut guard = this.state.borrow_mut();
                    if let Some(score) = guard.score_state_mut()
                        && score.lyric_input().is_some()
                    {
                        let _ = score.set_lyric_composition(value);
                    }
                    drop(guard);
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    let value = lyric_input_value(input, cx);
                    let committed = {
                        let mut guard = this.state.borrow_mut();
                        if let Some(score) = guard.score_state_mut()
                            && score.lyric_input().is_some()
                        {
                            let _ = score.set_lyric_composition(value);
                            let _ = score.confirm_lyric_composition();
                            score.commit_lyric_input().is_ok()
                        } else {
                            false
                        }
                    };
                    if committed {
                        input.update(cx, |state, cx| state.set_value("", window, cx));
                        *this.message.borrow_mut() = "歌詞を確定しました".into();
                    }
                    cx.notify();
                }
                _ => {}
            },
        )
        .detach();
        Self {
            state,
            lyric_input,
            part_name_input,
            part_abbr_input,
            message: Rc::new(RefCell::new(String::new())),
            focus_handle: cx.focus_handle(),
            canvas_bounds: Rc::new(RefCell::new(None)),
            dragging: Rc::new(RefCell::new(false)),
            rect_drag: Rc::new(RefCell::new(None)),
            mode: Rc::new(Cell::new(ScoreUiMode::Input)),
            file_menu_open: Rc::new(Cell::new(false)),
            part_scroll: ScrollHandle::new(),
        }
    }
}

impl EventEmitter<PanelEvent> for ScoreViewPanel {}

impl Focusable for ScoreViewPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for ScoreViewPanel {
    fn panel_name(&self) -> &'static str {
        "ScoreViewPanel"
    }
}

impl Panel for ScoreViewPanel {
    fn tab_name(&self, _cx: &App) -> Option<gpui::SharedString> {
        Some("譜面".into())
    }
    fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        "譜面"
    }
}

impl Render for ScoreViewPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = ThemeTokens::for_theme(self.state.borrow().theme());
        let (data, statuses, parts_snapshot, warnings, error, meta) = {
            let guard = self.state.borrow();
            let data = guard.score_state().map(ScoreCanvasData::from_state);
            let mut statuses = Vec::new();
            let mut warnings = Vec::new();
            let mut error = None;
            let mut parts_snapshot: Vec<(kss_score_model::PartId, String, String, u32, bool)> =
                Vec::new();
            let mut meta = (
                0_usize,
                0_usize,
                0_usize,
                NoteType::Quarter,
                0_u8,
                false,
                false,
                1_u32,
                false,
                0_usize,
                1_usize,
                1.0_f64,
            );
            if let Some(score) = guard.score_state() {
                let (nt, dots) = score.input_duration();
                let pages = score.layout().pages.len().max(1);
                meta = (
                    score.score().note_count(),
                    score.selected_notes().len(),
                    score.score().measure_count(),
                    nt,
                    dots,
                    score.input_is_rest(),
                    score.note_input_mode(),
                    score.active_staff(),
                    score.has_clipboard(),
                    score.view().page,
                    pages,
                    score.view().zoom,
                );
                let active_pid = score.active_part();
                for p in score.score().parts() {
                    parts_snapshot.push((
                        p.id(),
                        p.name().to_string(),
                        p.abbreviation().unwrap_or("").to_string(),
                        p.staff_count(),
                        active_pid == Some(p.id()),
                    ));
                }
                statuses.push(format!(
                    "音符 {} · 小節 {} · 選択 {}件 · ページ {}/{} · zoom {:.2} · コピー {}",
                    score.score().note_count(),
                    score.score().measure_count(),
                    score.selected_notes().len(),
                    score.view().page + 1,
                    pages,
                    score.view().zoom,
                    if score.has_clipboard() {
                        "あり"
                    } else {
                        "なし"
                    }
                ));
                if let Some(lyric) = score.lyric_input() {
                    statuses.push(format!(
                        "歌詞IME 確定:{} 未確定:{}",
                        lyric.committed, lyric.composition
                    ));
                }
                error = score.last_error().map(str::to_string);
                warnings.extend(score.import_warning_lines());
            }
            (data, statuses, parts_snapshot, warnings, error, meta)
        };
        let (
            note_count,
            selected_count,
            _measure_count,
            input_nt,
            input_dots,
            input_rest,
            note_input_on,
            active_staff,
            has_clipboard,
            _page_index,
            _page_count,
            _view_zoom,
        ) = meta;
        let mode = self.mode.get();
        let file_menu_open = self.file_menu_open.get();
        let message = self.message.borrow().clone();
        let weak = cx.weak_entity();
        let state = self.state.clone();
        let canvas_data = data;
        let canvas_tokens = tokens;
        let canvas_bounds_for_paint = self.canvas_bounds.clone();
        let score_canvas = canvas(
            move |bounds, _window, _cx| {
                *canvas_bounds_for_paint.borrow_mut() = Some((
                    (bounds.origin.x / px(1.0)) as f64,
                    (bounds.origin.y / px(1.0)) as f64,
                    (bounds.size.width / px(1.0)) as f64,
                    (bounds.size.height / px(1.0)) as f64,
                ));
                (canvas_data.clone(), canvas_tokens)
            },
            move |bounds, (data, tokens), window, cx| {
                if let Some(data) = &data {
                    paint_score_canvas(window, cx, bounds, data, &tokens);
                }
            },
        );
        let sep = || {
            div()
                .w(px(1.0))
                .h(px(18.0))
                .flex_none()
                .mx(px(tokens.spacing_xs))
                .bg(rgb(tokens.border))
        };
        let duration_label = match input_nt {
            NoteType::Whole => "全",
            NoteType::Half => "2分",
            NoteType::Quarter => "4分",
            NoteType::Eighth => "8分",
            NoteType::Sixteenth => "16分",
            _ => "音価",
        };

        // 上部 48px 単一コマンドバー: 新規 / undo・redo / モード / ファイル / 表示。
        let mode_cell = self.mode.clone();
        let mode_button = |id: &'static str, label: &'static str, target: ScoreUiMode| {
            let cell = mode_cell.clone();
            let weak_mode = weak.clone();
            compact_tool_button(
                id,
                label,
                &tokens,
                mode == target,
                move |_ev, _window, cx| {
                    cell.set(target);
                    let _ = weak_mode.update(cx, |_, cx| cx.notify());
                },
            )
        };
        let new_group = div()
            .flex()
            .flex_none()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .h(px(34.0))
            .p(px(2.0))
            .rounded(px(tokens.radius_panel))
            .bg(rgb(tokens.background))
            .border_1()
            .border_color(rgb(tokens.border))
            .child(
                div()
                    .px(px(tokens.spacing_xs))
                    .font(ui_font_weight(500.0))
                    .text_size(px(tokens.font_size_sm))
                    .text_color(rgb(tokens.text_muted))
                    .child("新規"),
            )
            .child(compact_tool_button(
                "score-new",
                "4小節",
                &tokens,
                false,
                score_click!(state, weak, |score| score.reset_new_score()),
            ))
            .child(compact_tool_button(
                "score-new8",
                "8小節",
                &tokens,
                false,
                score_click!(state, weak, |score| score.reset_new_score_with_measures(8)),
            ))
            .child(compact_tool_button(
                "score-new16",
                "16小節",
                &tokens,
                false,
                score_click!(state, weak, |score| score.reset_new_score_with_measures(16)),
            ));
        let mode_group = div()
            .flex()
            .flex_none()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .h(px(34.0))
            .p(px(2.0))
            .rounded(px(tokens.radius_panel))
            .bg(rgb(tokens.background))
            .border_1()
            .border_color(rgb(tokens.border))
            .child(mode_button("score-mode-input", "入力", ScoreUiMode::Input))
            .child(mode_button("score-mode-edit", "編集", ScoreUiMode::Edit))
            .child(mode_button("score-mode-part", "パート", ScoreUiMode::Part));
        let file_cell = self.file_menu_open.clone();
        let untiled_file_button = compact_tool_button(
            "score-file-menu",
            if file_menu_open {
                "ファイル ▴"
            } else {
                "ファイル ▾"
            },
            &tokens,
            file_menu_open,
            {
                let cell = file_cell.clone();
                let weak_file = weak.clone();
                move |_ev, _window, cx| {
                    cell.set(!file_menu_open);
                    let _ = weak_file.update(cx, |_, cx| cx.notify());
                }
            },
        );
        let command_bar = div()
            .w_full()
            .min_h(px(48.0))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(tokens.spacing_sm))
            .px(px(tokens.spacing_md))
            .py(px(tokens.spacing_xs))
            .bg(rgb(tokens.surface))
            .border_b_1()
            .border_color(rgb(tokens.border))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(tokens.spacing_xs))
                    .min_w(px(0.0))
                    .child(new_group)
                    .child(sep())
                    .child(compact_icon_tool_button(
                        "score-undo",
                        IconKind::Undo,
                        "元に戻す",
                        &tokens,
                        false,
                        score_click!(state, weak, |score| score.undo()),
                    ))
                    .child(compact_icon_tool_button(
                        "score-redo",
                        IconKind::Redo,
                        "やり直し",
                        &tokens,
                        false,
                        score_click!(state, weak, |score| score.redo()),
                    ))
                    .child(sep())
                    .child(mode_group),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .flex_row()
                    .items_center()
                    .gap(px(tokens.spacing_xs))
                    .child(untiled_file_button)
                    .child(sep())
                    .child(compact_tool_button(
                        "score-prev-page",
                        "前ページ",
                        &tokens,
                        false,
                        score_click!(state, weak, |score| score.prev_page()),
                    ))
                    .child(compact_tool_button(
                        "score-next-page",
                        "次ページ",
                        &tokens,
                        false,
                        score_click!(state, weak, |score| score.next_page()),
                    ))
                    .child(compact_tool_button(
                        "score-follow",
                        "追従",
                        &tokens,
                        false,
                        score_click!(state, weak, |score| score.follow_playback_cursor()),
                    ))
                    .child(compact_tool_button(
                        "score-zoom-out",
                        "−",
                        &tokens,
                        false,
                        score_click!(state, weak, |score| score.zoom_view_by(0.8)),
                    ))
                    .child(compact_tool_button(
                        "score-zoom-in",
                        "＋",
                        &tokens,
                        false,
                        score_click!(state, weak, |score| score.zoom_view_by(1.25)),
                    )),
            );

        // ファイルポップオーバー（ファイルボタンで開閉。既存 ID を維持）。
        let file_strip = div()
            .id("score-file-strip")
            .w_full()
            .flex_none()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(tokens.spacing_xs))
            .px(px(tokens.spacing_md))
            .py(px(tokens.spacing_xs))
            .bg(rgb(tokens.surface_alt))
            .border_b_1()
            .border_color(rgb(tokens.border))
            .on_mouse_down_out({
                let cell = file_cell.clone();
                let weak_outside = weak.clone();
                move |_ev, _window, cx| {
                    if score_menu_should_close(cell.get(), None, true) {
                        cell.set(false);
                        let _ = weak_outside.update(cx, |_, cx| cx.notify());
                    }
                }
            })
            .child(text_label("ファイル", &tokens, TextKind::Muted))
            .child(compact_tool_button(
                "xml-import",
                "MusicXMLを開く",
                &tokens,
                false,
                open_file_click!(
                    state,
                    weak,
                    self.message.clone(),
                    "MusicXMLファイルを開く",
                    |s: &mut ShellState, p: &std::path::Path| {
                        let score = s
                            .score_state_mut()
                            .ok_or_else(|| "譜面コンテナ未初期化".to_string())?;
                        let report = score.import_musicxml_file(p)?;
                        let notes = score.score().note_count();
                        Ok(format!(
                            "MusicXMLを開きました: {}（{} 音符、未対応 {} 件）",
                            p.display(),
                            notes,
                            report.unsupported_elements.len()
                        ))
                    }
                ),
            ))
            .child(compact_tool_button(
                "xml-export",
                "MusicXMLを保存",
                &tokens,
                false,
                save_file_click!(
                    state,
                    weak,
                    self.message.clone(),
                    "score.musicxml",
                    |s: &mut ShellState, p: &std::path::Path| {
                        let score = s
                            .score_state_mut()
                            .ok_or_else(|| "譜面コンテナ未初期化".to_string())?;
                        let bytes = score.export_musicxml().len();
                        score.export_musicxml_file(p)?;
                        Ok(format!(
                            "MusicXMLを保存しました ({bytes} bytes): {}",
                            p.display()
                        ))
                    }
                ),
            ))
            .child(sep())
            .child(compact_tool_button(
                "score-project-open",
                "プロジェクトを開く",
                &tokens,
                false,
                open_file_click!(
                    state,
                    weak,
                    self.message.clone(),
                    "プロジェクトファイルを開く",
                    |s: &mut ShellState, p: &std::path::Path| s
                        .load_project_file(p)
                        .map(|r| r.summary())
                ),
            ))
            .child(compact_tool_button(
                "score-project-save",
                "プロジェクトを保存",
                &tokens,
                false,
                save_file_click!(
                    state,
                    weak,
                    self.message.clone(),
                    "untitled.kssproj",
                    |s: &mut ShellState, p: &std::path::Path| s
                        .save_project_file(p)
                        .map(|_| format!("プロジェクトを保存しました: {}", p.display()))
                ),
            ))
            .child(div().flex_1().min_w(px(8.0)))
            .child(text_label(
                "「ファイル」を再クリックで閉じる",
                &tokens,
                TextKind::Muted,
            ));

        // 入力モードの楽譜直下ドック。現行の入力状態を選択状態で可視化する。
        let input_dock_row1 = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(tokens.spacing_xs))
            .child(tool_button(
                "score-note-input-mode",
                if note_input_on {
                    "音符入力 ON"
                } else {
                    "音符入力 OFF"
                },
                &tokens,
                note_input_on,
                score_click!(state, weak, |score| score.toggle_note_input_mode()),
            ))
            .child(sep())
            .child(tool_button(
                "dur-whole",
                "全",
                &tokens,
                input_nt == NoteType::Whole,
                score_click!(state, weak, |score| score
                    .set_input_duration(NoteType::Whole, 0)),
            ))
            .child(tool_button(
                "dur-half",
                "2分",
                &tokens,
                input_nt == NoteType::Half,
                score_click!(state, weak, |score| score
                    .set_input_duration(NoteType::Half, 0)),
            ))
            .child(tool_button(
                "dur-quarter",
                "4分",
                &tokens,
                input_nt == NoteType::Quarter,
                score_click!(state, weak, |score| score
                    .set_input_duration(NoteType::Quarter, 0)),
            ))
            .child(tool_button(
                "dur-eighth",
                "8分",
                &tokens,
                input_nt == NoteType::Eighth,
                score_click!(state, weak, |score| score
                    .set_input_duration(NoteType::Eighth, 0)),
            ))
            .child(tool_button(
                "dur-sixteenth",
                "16分",
                &tokens,
                input_nt == NoteType::Sixteenth,
                score_click!(state, weak, |score| score
                    .set_input_duration(NoteType::Sixteenth, 0)),
            ))
            .child(tool_button(
                "score-toggle-dot",
                "付点",
                &tokens,
                input_dots > 0,
                score_click!(state, weak, |score| {
                    let (t, d) = score.input_duration();
                    score.set_input_duration(t, if d == 0 { 1 } else { 0 })
                }),
            ))
            .child(tool_button(
                "rest-toggle",
                "休符",
                &tokens,
                input_rest,
                score_click!(state, weak, |score| {
                    let next = !score.input_is_rest();
                    score.set_input_rest(next);
                }),
            ))
            .child(div().flex_1().min_w(px(8.0)))
            .child(tool_button(
                "score-add-note",
                "音符追加",
                &tokens,
                false,
                score_click!(state, weak, |score| score.insert_at_cursor()),
            ))
            .child(tool_button(
                "score-add-rest",
                "休符追加",
                &tokens,
                false,
                score_click!(state, weak, |score| {
                    score.set_input_rest(true);
                    let r = score.insert_at_cursor();
                    score.set_input_rest(false);
                    r
                }),
            ));
        let input_dock_row2 = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(tokens.spacing_xs))
            .child(text_label("音名", &tokens, TextKind::Muted))
            .child(tool_button(
                "pitch-c4",
                "C",
                &tokens,
                false,
                score_click!(state, weak, |score| score.insert_pitch(Step::C, 4, None)),
            ))
            .child(tool_button(
                "pitch-d4",
                "D",
                &tokens,
                false,
                score_click!(state, weak, |score| score.insert_pitch(Step::D, 4, None)),
            ))
            .child(tool_button(
                "pitch-e4",
                "E",
                &tokens,
                false,
                score_click!(state, weak, |score| score.insert_pitch(Step::E, 4, None)),
            ))
            .child(tool_button(
                "pitch-f4",
                "F",
                &tokens,
                false,
                score_click!(state, weak, |score| score.insert_pitch(Step::F, 4, None)),
            ))
            .child(tool_button(
                "pitch-g4",
                "G",
                &tokens,
                false,
                score_click!(state, weak, |score| score.insert_pitch(Step::G, 4, None)),
            ))
            .child(tool_button(
                "pitch-a4",
                "A",
                &tokens,
                false,
                score_click!(state, weak, |score| score.insert_pitch(Step::A, 4, None)),
            ))
            .child(tool_button(
                "pitch-b4",
                "B",
                &tokens,
                false,
                score_click!(state, weak, |score| score.insert_pitch(Step::B, 4, None)),
            ))
            .child(tool_button(
                "pitch-fs4",
                "F♯",
                &tokens,
                false,
                score_click!(state, weak, |score| score.insert_pitch(
                    Step::F,
                    4,
                    Some(Accidental::Sharp)
                )),
            ))
            .child(sep())
            .child(tool_button(
                "score-toggle-tie",
                "タイ",
                &tokens,
                false,
                score_click!(state, weak, |score| score.toggle_tie_selected()),
            ))
            .child(tool_button(
                "score-toggle-slur",
                "スラー",
                &tokens,
                false,
                score_click!(state, weak, |score| score.toggle_slur_selected()),
            ))
            .child(tool_button(
                "lyric-begin",
                "歌詞入力",
                &tokens,
                false,
                score_click!(state, weak, |score| score.begin_lyric_input(None)),
            ))
            .child(div().flex_1().min_w(px(8.0)))
            .child(
                div()
                    .font(ui_font_weight(500.0))
                    .text_size(px(tokens.font_size_sm))
                    .text_color(rgb(if note_input_on {
                        tokens.accent
                    } else {
                        tokens.text_muted
                    }))
                    .child(format!(
                        "{} · {}{} · {}",
                        if note_input_on {
                            "入力 ON"
                        } else {
                            "入力 OFF"
                        },
                        duration_label,
                        if input_dots > 0 { "・付点" } else { "" },
                        if input_rest { "休符" } else { "音符" }
                    )),
            );
        let input_dock = div()
            .w_full()
            .flex_none()
            .flex()
            .flex_col()
            .px(px(tokens.spacing_md))
            .pb(px(tokens.spacing_sm))
            .pt(px(tokens.spacing_xs))
            .bg(rgb(tokens.surface))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .px(px(tokens.spacing_md))
                    .py(px(tokens.spacing_sm))
                    .rounded(px(tokens.radius_panel))
                    .bg(rgb(tokens.surface_alt))
                    .border_1()
                    .border_color(rgb(tokens.border))
                    .child(input_dock_row1)
                    .child(input_dock_row2),
            );

        // 編集モードの文脈バー。選択数に応じて内容と無効状態を切り替える。
        let selection_chip = div()
            .h(px(dimensions::TOGGLE_HEIGHT))
            .px(px(tokens.spacing_sm))
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(tokens.radius))
            .bg(rgb(if selected_count > 0 {
                tokens.accent_soft
            } else {
                tokens.surface_alt
            }))
            .border_1()
            .border_color(rgb(if selected_count > 0 {
                tokens.accent
            } else {
                tokens.border
            }))
            .font(ui_font_weight(600.0))
            .text_size(px(tokens.font_size_sm))
            .text_color(rgb(if selected_count > 0 {
                tokens.accent
            } else {
                tokens.text_muted
            }))
            .child(if selected_count > 0 {
                format!("{selected_count}音選択")
            } else {
                "選択なし".to_string()
            });
        let edit_hint = if selected_count > 0 {
            "コピー・貼付け・移動・音高・タイ・スラーを編集できます"
        } else {
            "音符をクリック / ドラッグで選択（Shift+クリックで追加）"
        };
        let no_sel = selected_count == 0;
        let no_clip = !has_clipboard;
        let edit_dock_row1 = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(tokens.spacing_sm))
            .child(selection_chip)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .font(ui_font())
                    .text_size(px(tokens.font_size_sm))
                    .text_color(rgb(tokens.text_muted))
                    .child(edit_hint),
            );
        let edit_dock_row2 = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(tokens.spacing_xs))
            .child(compact_tool_button_disabled(
                "score-copy",
                "コピー",
                &tokens,
                no_sel,
                score_click!(state, weak, |score| score.copy_selected()),
            ))
            .child(compact_tool_button_disabled(
                "score-paste",
                "貼付け",
                &tokens,
                no_clip,
                score_click!(state, weak, |score| score.paste_at_cursor()),
            ))
            .child(compact_tool_button_disabled(
                "score-delete",
                "削除",
                &tokens,
                no_sel,
                score_click!(state, weak, |score| score.delete_selected()),
            ))
            .child(sep())
            .child(compact_tool_button_disabled(
                "score-nudge-left",
                "←移動",
                &tokens,
                no_sel,
                score_click!(state, weak, |score| {
                    score.nudge_selected_offset(-(kss_core::PPQ / 4))
                }),
            ))
            .child(compact_tool_button_disabled(
                "score-nudge-right",
                "→移動",
                &tokens,
                no_sel,
                score_click!(state, weak, |score| {
                    score.nudge_selected_offset(kss_core::PPQ / 4)
                }),
            ))
            .child(compact_tool_button_disabled(
                "score-pitch-up",
                "音高↑",
                &tokens,
                no_sel,
                score_click!(state, weak, |score| score.nudge_selected_pitch_steps(1)),
            ))
            .child(compact_tool_button_disabled(
                "score-pitch-down",
                "音高↓",
                &tokens,
                no_sel,
                score_click!(state, weak, |score| score.nudge_selected_pitch_steps(-1)),
            ))
            .child(compact_tool_button_disabled(
                "score-toggle-tie",
                "タイ",
                &tokens,
                no_sel,
                score_click!(state, weak, |score| score.toggle_tie_selected()),
            ))
            .child(compact_tool_button_disabled(
                "score-toggle-slur",
                "スラー",
                &tokens,
                no_sel,
                score_click!(state, weak, |score| score.toggle_slur_selected()),
            ))
            .child(sep())
            .child(compact_tool_button(
                "score-prev",
                "選択←",
                &tokens,
                false,
                score_click!(state, weak, |score| score.select_step(-1)),
            ))
            .child(compact_tool_button(
                "score-next",
                "選択→",
                &tokens,
                false,
                score_click!(state, weak, |score| score.select_step(1)),
            ))
            .child(sep())
            .child(compact_tool_button(
                "score-add-measure",
                "小節追加",
                &tokens,
                false,
                score_click!(state, weak, |score| score.add_measure()),
            ))
            .child(compact_tool_button(
                "score-remove-measure",
                "小節削除",
                &tokens,
                false,
                score_click!(state, weak, |score| score.remove_selected_measure()),
            ));
        let edit_dock = div()
            .w_full()
            .flex_none()
            .flex()
            .flex_col()
            .px(px(tokens.spacing_md))
            .pb(px(tokens.spacing_sm))
            .pt(px(tokens.spacing_xs))
            .bg(rgb(tokens.surface))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .px(px(tokens.spacing_md))
                    .py(px(tokens.spacing_sm))
                    .rounded(px(tokens.radius_panel))
                    .bg(rgb(tokens.surface_alt))
                    .border_1()
                    .border_color(rgb(tokens.border))
                    .child(edit_dock_row1)
                    .child(edit_dock_row2),
            );

        // パート一覧（クリックで選択し、名前・略称欄へ反映する）。パートモードでのみ表示。
        let mut part_rows = div().flex().flex_col().gap(px(tokens.spacing_xs));
        for (idx, (pid, pname, pabbr, nstaff, is_active)) in parts_snapshot.iter().enumerate() {
            let pid = *pid;
            let pname_cl = pname.clone();
            let pabbr_cl = pabbr.clone();
            let label = if pabbr.is_empty() {
                format!("{}. {}", idx + 1, pname)
            } else {
                format!("{}. {} / {}", idx + 1, pname, pabbr)
            };
            let sub_label = format!("{} スタッフ", nstaff);
            let bg = if *is_active {
                tokens.accent_soft
            } else {
                tokens.surface
            };
            let border = if *is_active {
                tokens.accent
            } else {
                tokens.border
            };
            let st = state.clone();
            let wk = weak.clone();
            let name_in = self.part_name_input.clone();
            let abbr_in = self.part_abbr_input.clone();
            let row_bg = if *is_active {
                tokens.accent_soft
            } else {
                tokens.surface
            };
            part_rows = part_rows.child(
                div()
                    .id(("score-part-row", idx))
                    .aria_label(label.clone())
                    .aria_selected(*is_active)
                    .cursor_pointer()
                    .focusable()
                    .w_full()
                    .min_h(px(40.0))
                    .px(px(tokens.spacing_sm))
                    .py(px(tokens.spacing_xs))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .items_start()
                    .gap(px(2.0))
                    .rounded(px(tokens.radius))
                    .bg(rgb(bg))
                    .border_1()
                    .border_color(rgb(border))
                    .hover(move |style| {
                        style.bg(rgb(if *is_active {
                            row_bg
                        } else {
                            mix_color(tokens.accent_soft, tokens.surface, 0.45)
                        }))
                    })
                    .focus_visible(move |style| style.border_2().border_color(rgb(tokens.focus)))
                    .text_color(rgb(tokens.text))
                    .on_click(move |_ev, window, cx| {
                        {
                            let mut guard = st.borrow_mut();
                            if let Some(score) = guard.score_state_mut() {
                                let _ = score.set_active_part(pid);
                            }
                            guard.note_edit(Instant::now());
                        }
                        name_in.update(cx, |s, cx| s.set_value(pname_cl.clone(), window, cx));
                        abbr_in.update(cx, |s, cx| s.set_value(pabbr_cl.clone(), window, cx));
                        let _ = wk.update(cx, |_, cx| cx.notify());
                    })
                    .child(
                        div()
                            .font(ui_font_weight(if *is_active { 600.0 } else { 500.0 }))
                            .text_size(px(tokens.font_size_sm))
                            .line_height(relative(1.15))
                            .child(label),
                    )
                    .child(
                        div()
                            .font(mono_font())
                            .text_size(px(tokens.font_size_sm))
                            .line_height(relative(1.0))
                            .text_color(rgb(if *is_active {
                                tokens.accent
                            } else {
                                tokens.text_muted
                            }))
                            .child(sub_label),
                    ),
            );
        }
        let apply_part_name = {
            let st = state.clone();
            let wk = weak.clone();
            let msg = self.message.clone();
            let name_in = self.part_name_input.clone();
            let abbr_in = self.part_abbr_input.clone();
            move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                let name = name_in.read(cx).value().trim().to_string();
                let abbr = abbr_in.read(cx).value().trim().to_string();
                let result: std::result::Result<String, String> = if name.is_empty() {
                    Err("パート名が空です".into())
                } else {
                    let mut guard = st.borrow_mut();
                    let result = if let Some(score) = guard.score_state_mut() {
                        match score.active_part_id() {
                            Ok(pid) => score
                                .rename_part(
                                    pid,
                                    name.clone(),
                                    if abbr.is_empty() {
                                        None
                                    } else {
                                        Some(abbr.clone())
                                    },
                                )
                                .map(|()| format!("パート名を変更: {name}")),
                            Err(e) => Err(e),
                        }
                    } else {
                        Err("譜面コンテナが初期化されていません".into())
                    };
                    if result.is_ok() {
                        guard.note_edit(Instant::now());
                    }
                    result
                };
                *msg.borrow_mut() = match result {
                    Ok(s) => s,
                    Err(e) => format!("操作できませんでした: {e}"),
                };
                let _ = wk.update(cx, |_, cx| cx.notify());
            }
        };
        let part_editor = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(tokens.spacing_xs))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(text_label("パート名", &tokens, TextKind::Muted))
                    .child(Input::new(&self.part_name_input).w(px(164.0)))
                    .child(text_label("略称", &tokens, TextKind::Muted))
                    .child(Input::new(&self.part_abbr_input).w(px(164.0)))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .child(tool_button(
                                "score-apply-part-name",
                                "適用",
                                &tokens,
                                false,
                                apply_part_name,
                            )),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(text_label("歌詞", &tokens, TextKind::Muted))
                    .child(Input::new(&self.lyric_input).w(px(164.0))),
            );
        let staff_group = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .h(px(34.0))
            .p(px(2.0))
            .rounded(px(tokens.radius_panel))
            .bg(rgb(tokens.background))
            .border_1()
            .border_color(rgb(tokens.border))
            .child(compact_tool_button(
                "staff-1",
                "上段",
                &tokens,
                active_staff == 1,
                score_click!(state, weak, |score| score.set_active_staff(1)),
            ))
            .child(compact_tool_button(
                "staff-2",
                "下段",
                &tokens,
                active_staff == 2,
                score_click!(state, weak, |score| score.set_active_staff(2)),
            ));
        let part_rail = div()
            .w(px(dimensions::SCORE_PART_RAIL_WIDTH))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(tokens.spacing_sm))
            .p(px(tokens.spacing_sm))
            .bg(rgb(tokens.surface))
            .border_r_1()
            .border_color(rgb(tokens.border))
            .overflow_hidden()
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(text_label("パート", &tokens, TextKind::Muted))
                    .child(
                        div()
                            .font(mono_font())
                            .text_size(px(tokens.font_size_sm))
                            .text_color(rgb(tokens.text_muted))
                            .child(format!("{}", parts_snapshot.len())),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(tokens.spacing_xs))
                    .child(compact_tool_button(
                        "part-add",
                        "パート追加",
                        &tokens,
                        false,
                        command_click!(state, weak, "score.add_part"),
                    ))
                    .child(compact_tool_button(
                        "part-remove",
                        "パート削除",
                        &tokens,
                        false,
                        command_click!(state, weak, "score.remove_part"),
                    )),
            )
            .child(
                div()
                    .id("score-part-list")
                    .w_full()
                    .max_h(px(156.0))
                    .scrollbar_width(px(8.0))
                    .track_scroll(&self.part_scroll)
                    .overflow_y_scroll()
                    .child(part_rows),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(tokens.spacing_xs))
                    .child(compact_tool_button(
                        "score-part-up",
                        "上へ",
                        &tokens,
                        false,
                        command_click!(state, weak, "score.move_part_up"),
                    ))
                    .child(compact_tool_button(
                        "score-part-down",
                        "下へ",
                        &tokens,
                        false,
                        command_click!(state, weak, "score.move_part_down"),
                    ))
                    .child(compact_tool_button(
                        "part-next",
                        "次パート",
                        &tokens,
                        false,
                        command_click!(state, weak, "score.next_part"),
                    )),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(tokens.spacing_xs))
                    .child(staff_group),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(tokens.spacing_xs))
                    .child(compact_tool_button(
                        "score-add-measure",
                        "小節追加",
                        &tokens,
                        false,
                        score_click!(state, weak, |score| score.add_measure()),
                    ))
                    .child(compact_tool_button(
                        "score-remove-measure",
                        "小節削除",
                        &tokens,
                        false,
                        score_click!(state, weak, |score| score.remove_selected_measure()),
                    )),
            )
            .child(div().w_full().h(px(1.0)).bg(rgb(tokens.border)))
            .child(part_editor);

        // 空譜面の非侵襲ヒント（キャンバスの上に置き、入力を妨げない）。
        let empty_hint_card = div()
            .w_full()
            .flex_none()
            .px(px(tokens.spacing_md))
            .pt(px(tokens.spacing_sm))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(tokens.spacing_md))
                    .px(px(tokens.spacing_md))
                    .py(px(tokens.spacing_sm))
                    .rounded(px(tokens.radius_panel))
                    .bg(rgb(tokens.surface_alt))
                    .border_1()
                    .border_color(rgb(tokens.border))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .font(ui_font_weight(600.0))
                                    .text_size(px(tokens.font_size))
                                    .text_color(rgb(tokens.text))
                                    .child("最初の音符を置いてみましょう"),
                            )
                            .child(
                                div()
                                    .font(ui_font())
                                    .text_size(px(tokens.font_size_sm))
                                    .text_color(rgb(tokens.text_muted))
                                    .child(
                                        "n 音符入力 · a–g 音名 · r 休符 · 1–6 音価 · クリックで選択",
                                    ),
                            ),
                    )
                    .child(tool_button(
                        "score-empty-add-note",
                        "音符を追加",
                        &tokens,
                        false,
                        score_click!(state, weak, |score| score.insert_at_cursor()),
                    ))
                    .child(tool_button(
                        "score-empty-xml-open",
                        "MusicXMLを開く",
                        &tokens,
                        false,
                        open_file_click!(
                            state,
                            weak,
                            self.message.clone(),
                            "MusicXMLファイルを開く",
                            |s: &mut ShellState, p: &std::path::Path| {
                                let score = s
                                    .score_state_mut()
                                    .ok_or_else(|| "譜面コンテナ未初期化".to_string())?;
                                let report = score.import_musicxml_file(p)?;
                                let notes = score.score().note_count();
                                Ok(format!(
                                    "MusicXMLを開きました: {}（{} 音符、未対応 {} 件）",
                                    p.display(),
                                    notes,
                                    report.unsupported_elements.len()
                                ))
                            }
                        ),
                    )),
            );

        let mut status_strip = div()
            .w_full()
            .flex_none()
            .px(px(tokens.spacing_md))
            .py(px(tokens.spacing_xs))
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(tokens.spacing_sm))
            .font(ui_font())
            .text_size(px(tokens.font_size_sm))
            .text_color(rgb(tokens.text_muted));
        for line in statuses {
            status_strip = status_strip.child(text_label(line, &tokens, TextKind::Muted));
        }
        if !message.is_empty() {
            status_strip = status_strip.child(text_label(message, &tokens, TextKind::Muted));
        }
        let show_empty_hint = note_count == 0 && error.is_none();
        div()
            .id("score-view-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(tokens.background))
            .font(ui_font())
            .text_color(rgb(tokens.text))
            .on_action(score_action!(state, weak, ScoreCopyNote, |score| score.copy_selected()))
            .on_action(score_action!(state, weak, ScorePasteNote, |score| score.paste_at_cursor()))
            .on_action(score_action!(state, weak, ScoreDeleteNote, |score| score
                .delete_selected()))
            .on_action(score_action!(state, weak, ScoreAddMeasure, |score| score.add_measure()))
            .on_action(score_action!(state, weak, ScoreRemoveMeasure, |score| {
                score.remove_selected_measure()
            }))
            .on_action(score_action!(state, weak, ScorePrevPage, |score| score.prev_page()))
            .on_action(score_action!(state, weak, ScoreNextPage, |score| score.next_page()))
            .on_action(score_action!(state, weak, ScoreFollowPlayback, |score| {
                score.follow_playback_cursor()
            }))
            .on_action(score_action!(state, weak, ScoreNudgeLeft, |score| score
                .nudge_selected_offset(-(kss_core::PPQ / 4))))
            .on_action(score_action!(state, weak, ScoreNudgeRight, |score| score
                .nudge_selected_offset(kss_core::PPQ / 4)))
            .on_key_down({
                let state = state.clone();
                let weak = weak.clone();
                let message = self.message.clone();
                let file_cell = self.file_menu_open.clone();
                let mode_cell = self.mode.clone();
                let part_scroll = self.part_scroll.clone();
                let part_name_input = self.part_name_input.clone();
                let part_abbr_input = self.part_abbr_input.clone();
                move |event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut App| {
                    let ks = &event.keystroke;
                    // Score ファイルメニューは Esc で閉じる。
                    if score_menu_should_close(file_cell.get(), Some(ks.key.as_str()), false) {
                        file_cell.set(false);
                        let _ = weak.update(cx, |_, cx| cx.notify());
                        return;
                    }
                    // テキスト入力（歌詞 IME・パート名欄等）にフォーカス中はキーボード音符入力をしない。
                    if window.has_focused_input(cx) {
                        return;
                    }
                    // パートモードの ↑/↓ はパート一覧選択＋スクロール追従。
                    if mode_cell.get() == ScoreUiMode::Part
                        && matches!(ks.key.as_str(), "up" | "down")
                        && !ks.modifiers.alt
                        && !ks.modifiers.control
                        && !ks.modifiers.platform
                        && !ks.modifiers.shift
                    {
                        let delta = if ks.key == "up" { -1 } else { 1 };
                        let outcome: Result<Option<(usize, String, String)>, String> = {
                            let mut guard = state.borrow_mut();
                            let res = if let Some(score) = guard.score_state_mut() {
                                match score.select_adjacent_part(delta) {
                                    Ok(Some(idx)) => {
                                        let (name, abbr) = score
                                            .score()
                                            .parts()
                                            .nth(idx)
                                            .map(|p| {
                                                (
                                                    p.name().to_string(),
                                                    p.abbreviation().unwrap_or("").to_string(),
                                                )
                                            })
                                            .unwrap_or_default();
                                        Ok(Some((idx, name, abbr)))
                                    }
                                    Ok(None) => Ok(None),
                                    Err(e) => Err(e),
                                }
                            } else {
                                Ok(None)
                            };
                            if res.as_ref().is_ok_and(|v| v.is_some()) {
                                guard.note_edit(Instant::now());
                            }
                            res
                        };
                        match outcome {
                            Ok(Some((idx, name, abbr))) => {
                                part_scroll.scroll_to_item(idx);
                                part_name_input.update(cx, |input, cx| {
                                    input.set_value(name.clone(), window, cx);
                                });
                                part_abbr_input.update(cx, |input, cx| {
                                    input.set_value(abbr.clone(), window, cx);
                                });
                                let _ = weak.update(cx, |_, cx| cx.notify());
                                return;
                            }
                            Err(e) => {
                                *message.borrow_mut() = format!("操作できませんでした: {e}");
                                let _ = weak.update(cx, |_, cx| cx.notify());
                                return;
                            }
                            Ok(None) => return,
                        }
                    }
                    let mods = KeyModifiers {
                        shift: ks.modifiers.shift,
                        alt: ks.modifiers.alt,
                        control: ks.modifiers.control,
                        platform: ks.modifiers.platform,
                    };
                    let result = {
                        let mut guard = state.borrow_mut();
                        match guard.score_state_mut() {
                            Some(score) => score.handle_score_key(&ks.key, mods),
                            None => Ok(false),
                        }
                    };
                    match result {
                        Ok(true) => {
                            let mut guard = state.borrow_mut();
                            guard.note_edit(Instant::now());
                            drop(guard);
                            let _ = weak.update(cx, |_, cx| cx.notify());
                        }
                        Ok(false) => {}
                        Err(e) => {
                            *message.borrow_mut() = format!("操作できませんでした: {e}");
                            let _ = weak.update(cx, |_, cx| cx.notify());
                        }
                    }
                }
            })
            .when(!warnings.is_empty(), |this| {
                this.child(
                    div()
                        .w_full()
                        .px(px(tokens.spacing_md))
                        .pt(px(tokens.spacing_xs))
                        .child(banner(BannerKind::Warn, warnings.join(" / "), &tokens)),
                )
            })
            .when_some(error, |this, e| {
                this.child(
                    div()
                        .w_full()
                        .px(px(tokens.spacing_md))
                        .pt(px(tokens.spacing_xs))
                        .child(banner(BannerKind::Danger, e, &tokens)),
                )
            })
            .child(command_bar)
            .when(file_menu_open, |this| {
                this.child(
                    file_strip.with_animation(
                        ("score-file-strip-anim", file_menu_open as usize),
                        Animation::new(tokens.motion.duration_micro)
                            .with_easing(|t| 1.0 - (1.0 - t).powi(2)),
                        |el, t| el.opacity(t).mt(px(-4.0 * (1.0 - t))),
                    ),
                )
            })
            .child(status_strip)
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h(px(160.0))
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_stretch()
                    .when(mode == ScoreUiMode::Part, |this| this.child(part_rail))
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .when(show_empty_hint, |this| this.child(empty_hint_card))
                            .child(
                                div()
                                    .flex_1()
                                    .min_h(px(120.0))
                                    .min_w(px(0.0))
                                    .bg(rgb(tokens.surface))
                                    .on_mouse_down(gpui::MouseButton::Left, {
                                        let state = state.clone();
                                        let weak = weak.clone();
                                        let bounds = self.canvas_bounds.clone();
                                        let dragging = self.dragging.clone();
                                        let rect_drag = self.rect_drag.clone();
                                        move |event: &gpui::MouseDownEvent,
                                              _window: &mut Window,
                                              cx: &mut App| {
                                            let wx = (event.position.x / px(1.0)) as f64;
                                            let wy = (event.position.y / px(1.0)) as f64;
                                            if let Some((x, y)) =
                                                score_page_point(&state, &bounds, wx, wy)
                                            {
                                                let extend = event.modifiers.shift;
                                                let hit = {
                                                    let mut guard = state.borrow_mut();
                                                    guard
                                                        .score_state_mut()
                                                        .and_then(|s| {
                                                            s.select_at_page_point_extended(
                                                                x, y, extend,
                                                            )
                                                            .ok()
                                                        })
                                                        .flatten()
                                                };
                                                *dragging.borrow_mut() = hit.is_some();
                                                // 空き場所でのドラッグ開始は矩形選択として記録する。
                                                *rect_drag.borrow_mut() =
                                                    if hit.is_some() { None } else { Some((x, y)) };
                                            }
                                            let _ = weak.update(cx, |_, cx| cx.notify());
                                        }
                                    })
                                    .on_mouse_move({
                                        let state = state.clone();
                                        let weak = weak.clone();
                                        let bounds = self.canvas_bounds.clone();
                                        let dragging = self.dragging.clone();
                                        let rect_drag = self.rect_drag.clone();
                                        move |event: &gpui::MouseMoveEvent,
                                              _window: &mut Window,
                                              cx: &mut App| {
                                            if !event.dragging() {
                                                return;
                                            }
                                            let wx = (event.position.x / px(1.0)) as f64;
                                            let wy = (event.position.y / px(1.0)) as f64;
                                            // 矩形選択中は矩形内の音符を選択する。
                                            if let Some((sx, sy)) = *rect_drag.borrow() {
                                                if let Some((x, y)) =
                                                    score_page_point(&state, &bounds, wx, wy)
                                                {
                                                    let mut guard = state.borrow_mut();
                                                    if let Some(score) = guard.score_state_mut() {
                                                        score.select_notes_in_page_rect(
                                                            sx, sy, x, y,
                                                        );
                                                    }
                                                }
                                                let _ = weak.update(cx, |_, cx| cx.notify());
                                                return;
                                            }
                                            if !*dragging.borrow() {
                                                return;
                                            }
                                            if let Some((x, y)) =
                                                score_page_point(&state, &bounds, wx, wy)
                                            {
                                                let mut guard = state.borrow_mut();
                                                if let Some(score) = guard.score_state_mut() {
                                                    let _ = score.drag_selected_to_page_x(x);
                                                    let _ = score.drag_selected_to_page_y(y);
                                                }
                                            }
                                            let _ = weak.update(cx, |_, cx| cx.notify());
                                        }
                                    })
                                    .on_mouse_up(gpui::MouseButton::Left, {
                                        let dragging = self.dragging.clone();
                                        let rect_drag = self.rect_drag.clone();
                                        move |_: &gpui::MouseUpEvent,
                                              _: &mut Window,
                                              _: &mut App| {
                                            *dragging.borrow_mut() = false;
                                            *rect_drag.borrow_mut() = None;
                                        }
                                    })
                                    .on_mouse_up_out(gpui::MouseButton::Left, {
                                        let dragging = self.dragging.clone();
                                        let rect_drag = self.rect_drag.clone();
                                        move |_: &gpui::MouseUpEvent,
                                              _: &mut Window,
                                              _: &mut App| {
                                            *dragging.borrow_mut() = false;
                                            *rect_drag.borrow_mut() = None;
                                        }
                                    })
                                    .on_scroll({
                                        let state = state.clone();
                                        let weak = weak.clone();
                                        move |event: &gpui::ScrollEvent,
                                              _window: &mut Window,
                                              cx: &mut App| {
                                            let (dx, dy) = match event.delta {
                                                gpui::ScrollDelta::Lines(p) => {
                                                    (p.x as f64 * 48.0, p.y as f64 * 48.0)
                                                }
                                                gpui::ScrollDelta::Pixels(p) => {
                                                    ((p.x / px(1.0)) as f64, (p.y / px(1.0)) as f64)
                                                }
                                            };
                                            let (dx, dy) = if event.modifiers.shift {
                                                (dy, 0.0)
                                            } else {
                                                (dx, dy)
                                            };
                                            if dx == 0.0 && dy == 0.0 {
                                                return;
                                            }
                                            {
                                                let mut guard = state.borrow_mut();
                                                if let Some(score) = guard.score_state_mut() {
                                                    score.scroll_view_by(dx, dy);
                                                }
                                            }
                                            let _ = weak.update(cx, |_, cx| cx.notify());
                                        }
                                    })
                                    .child(score_canvas.size_full()),
                            )
                            .when(mode == ScoreUiMode::Input, |this| {
                                this.child(
                                    input_dock.with_animation(
                                        ("score-dock-anim", 0usize),
                                        Animation::new(tokens.motion.duration_small)
                                            .with_easing(|t| 1.0 - (1.0 - t).powi(2)),
                                        |el, t| el.opacity(t).mt(px(-4.0 * (1.0 - t))),
                                    ),
                                )
                            })
                            .when(mode == ScoreUiMode::Edit, |this| {
                                this.child(
                                    edit_dock.with_animation(
                                        ("score-dock-anim", 1usize),
                                        Animation::new(tokens.motion.duration_small)
                                            .with_easing(|t| 1.0 - (1.0 - t).powi(2)),
                                        |el, t| el.opacity(t).mt(px(-4.0 * (1.0 - t))),
                                    ),
                                )
                            }),
                    ),
            )
    }
}

/// パネル ID の描画バックエンド種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelKind {
    /// 音声波形パネル。
    AudioWaveform,
    /// リージョンインスペクタ。
    AudioInspector,
    /// 譜面ビュー。
    ScoreView,
    /// DAW マルチトラック・タイムライン。
    DawTimeline,
    /// DAW ミキサー。
    DawMixer,
    /// DAW ピアノロール。
    DawPianoRoll,
    /// DAW プラグインラック。
    DawPluginRack,
    /// DAW ビット低減 FX。
    DawBitReduction,
    /// Retro パネル（ピアノロール＋SFZ＋ビット低減）。
    RetroView,
    /// 音MAD パネル。
    Mad,
    /// 画面鍵盤（DAW/Retro 共通、ライブ試聴）。
    ScreenKeyboard,
    /// 後続タスク／未実装のプレースホルダ。
    Placeholder,
}

/// マニフェストのパネル ID から実際の描画種別を引く。
///
/// DAW プロファイルの 3 パネルはすべてネイティブ実装へ写像される。
pub fn panel_kind(panel_id: &str) -> PanelKind {
    match panel_id {
        "audio-waveform" => PanelKind::AudioWaveform,
        "audio-inspector" => PanelKind::AudioInspector,
        "score-view" => PanelKind::ScoreView,
        "daw-timeline" => PanelKind::DawTimeline,
        "daw-mixer" => PanelKind::DawMixer,
        "daw-piano-roll" => PanelKind::DawPianoRoll,
        "daw-plugin-rack" => PanelKind::DawPluginRack,
        "daw-bit-reduction" => PanelKind::DawBitReduction,
        "daw-pattern" | "retro-view" => PanelKind::RetroView,
        "daw-mad" => PanelKind::Mad,
        "daw-keyboard" | "retro-keyboard" => PanelKind::ScreenKeyboard,
        _ => PanelKind::Placeholder,
    }
}

#[derive(Debug, Clone, Copy)]
enum TimelineDrag {
    Move {
        region_id: kss_core::RegionId,
        grab_offset: i64,
    },
    TrimEnd {
        region_id: kss_core::RegionId,
    },
}

/// DAW マルチトラック・タイムライン（Center）。
///
/// kss-core の Track/Clip/Region を表示し、WAV 追加・移動・トリム・分割・削除、
/// トラック選択、再生位置表示を提供する。
pub struct DawTimelinePanel {
    state: SharedState,
    message: Rc<RefCell<String>>,
    focus_handle: FocusHandle,
    canvas_bounds: CanvasBounds,
    drag: Rc<RefCell<Option<TimelineDrag>>>,
}

impl DawTimelinePanel {
    fn new(state: SharedState, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            state,
            message: Rc::new(RefCell::new(String::new())),
            focus_handle: cx.focus_handle(),
            canvas_bounds: Rc::new(RefCell::new(None)),
            drag: Rc::new(RefCell::new(None)),
        }
    }
}

impl EventEmitter<PanelEvent> for DawTimelinePanel {}

impl Focusable for DawTimelinePanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for DawTimelinePanel {
    fn panel_name(&self) -> &'static str {
        "DawTimelinePanel"
    }
}

impl Panel for DawTimelinePanel {
    fn tab_name(&self, _cx: &App) -> Option<gpui::SharedString> {
        Some("タイムライン".into())
    }
    fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        "タイムライン"
    }
}

impl Render for DawTimelinePanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (tokens, tracks, regions, end_sample, playhead, region_peaks) = {
            let guard = self.state.borrow();
            let tokens = ThemeTokens::for_theme(guard.theme());
            let transport = guard.host().transport();
            let (tracks, regions) = match guard.daw_state() {
                Some(daw) => (daw.timeline_tracks(), daw.timeline_regions()),
                None => (Vec::new(), Vec::new()),
            };
            let end_sample = guard
                .daw_state()
                .map(|d| d.timeline_end_sample())
                .unwrap_or(0)
                .max(48_000);
            // 音声リージョンはメディアの WAV から実ピークを算出して描画する。
            let mut region_peaks: Vec<(u64, Vec<(f32, f32)>)> = Vec::new();
            if let Some(daw) = guard.daw_state() {
                let doc = daw.document();
                for reg in &regions {
                    if reg.is_midi {
                        continue;
                    }
                    let Some(clip) = doc.clip(reg.clip_id) else {
                        continue;
                    };
                    let kss_core::ClipKind::Audio { media_id } = clip.kind() else {
                        continue;
                    };
                    let Some(bytes) = doc.media_store().bytes(media_id) else {
                        continue;
                    };
                    let Ok(buffer) = kss_engine::decode_wav(bytes) else {
                        continue;
                    };
                    let peaks = kss_audio_editor::waveform::compute_peaks(
                        &buffer,
                        reg.offset_samples.max(0) as u64,
                        reg.length_samples,
                        reg.fade_in_samples,
                        reg.fade_out_samples,
                        128,
                    );
                    region_peaks.push((
                        reg.id.as_u64(),
                        peaks.iter().map(|p| (p.min, p.max)).collect(),
                    ));
                }
            }
            (
                tokens,
                tracks,
                regions,
                end_sample,
                transport.position.get(),
                region_peaks,
            )
        };
        let row_count = tracks.len().max(1);
        let empty_lane_messages: Vec<Option<String>> = tracks
            .iter()
            .map(|t| {
                empty_lane_placeholder(&t.name, regions.iter().any(|r| r.track_id == t.id))
                    .map(str::to_string)
            })
            .collect();
        let total_samples = end_sample.max(1);
        let playhead_frac = (playhead.max(0) as f64 / total_samples as f64).clamp(0.0, 1.0) as f32;
        let muted_ids: Vec<kss_core::TrackId> =
            tracks.iter().filter(|t| t.muted).map(|t| t.id).collect();
        let rects = layout_timeline(&tracks, &regions, total_samples, 1.0);
        let region_rows: Vec<TimelineRegionRow> = rects
            .iter()
            .filter_map(|rect| {
                let row = tracks.iter().position(|t| t.id == rect.track_id)?;
                let reg = regions.iter().find(|r| r.id == rect.id)?;
                let peaks = region_peaks
                    .iter()
                    .find(|(id, _)| *id == reg.id.as_u64())
                    .map(|(_, p)| p.clone())
                    .unwrap_or_default();
                Some((
                    rect.x,
                    rect.width,
                    row,
                    reg.selected,
                    muted_ids.contains(&rect.track_id),
                    peaks,
                ))
            })
            .collect();

        let weak = cx.weak_entity();
        let state = self.state.clone();
        let message = self.message.clone();
        let tokens_for_canvas = tokens;
        let bounds = self.canvas_bounds.clone();
        let drag = self.drag.clone();
        let canvas_bounds_for_paint = bounds.clone();
        let timeline_canvas = canvas(
            move |bounds, _window, _cx| {
                *canvas_bounds_for_paint.borrow_mut() = Some((
                    (bounds.origin.x / px(1.0)) as f64,
                    (bounds.origin.y / px(1.0)) as f64,
                    (bounds.size.width / px(1.0)) as f64,
                    (bounds.size.height / px(1.0)) as f64,
                ));
                (
                    region_rows.clone(),
                    row_count,
                    playhead_frac,
                    tokens_for_canvas,
                )
            },
            move |bounds, (rows, row_count, playhead_frac, tokens), window, _cx| {
                window.paint_quad(fill(bounds, rgb(tokens.background)));
                // ルーラー 24px＋トラック領域（A Quiet Console）。
                let ruler_h = px(dimensions::TIMELINE_RULER_HEIGHT);
                window.paint_quad(fill(bounds, rgb(tokens.background)));
                window.paint_quad(fill(
                    Bounds {
                        origin: bounds.origin,
                        size: size(bounds.size.width, ruler_h),
                    },
                    rgb(tokens.surface),
                ));
                window.paint_quad(fill(
                    Bounds {
                        origin: point(bounds.left(), bounds.top() + ruler_h - px(1.0)),
                        size: size(bounds.size.width, px(1.0)),
                    },
                    rgb(tokens.border),
                ));
                for i in 0..=16 {
                    let x = bounds.left() + bounds.size.width * (i as f32 / 16.0);
                    let major = i % 4 == 0;
                    let tick_h = if major { px(10.0) } else { px(5.0) };
                    window.paint_quad(fill(
                        Bounds {
                            origin: point(x, bounds.top() + ruler_h - tick_h),
                            size: size(px(1.0), tick_h),
                        },
                        rgb(if major {
                            tokens.text_muted
                        } else {
                            tokens.border
                        }),
                    ));
                }
                let area_top = bounds.top() + ruler_h;
                let area_h = (bounds.size.height - ruler_h).max(px(1.0));
                let row_h = area_h / row_count.max(1) as f32;
                for row in 0..row_count {
                    let y = area_top + row_h * row as f32;
                    if row % 2 == 1 {
                        window.paint_quad(fill(
                            Bounds {
                                origin: point(bounds.left(), y),
                                size: size(bounds.size.width, row_h - px(1.0)),
                            },
                            rgb(tokens.surface),
                        ));
                    }
                    window.paint_quad(fill(
                        Bounds {
                            origin: point(bounds.left(), y + row_h - px(1.0)),
                            size: size(bounds.size.width, px(1.0)),
                        },
                        rgb(tokens.border),
                    ));
                }
                for i in 1..4 {
                    let x = bounds.left() + bounds.size.width * (i as f32 / 4.0);
                    window.paint_quad(fill(
                        Bounds {
                            origin: point(x, area_top),
                            size: size(px(1.0), area_h),
                        },
                        rgb(tokens.border),
                    ));
                }
                for (rx, rw, row, selected, muted, peaks) in rows {
                    let x = bounds.left() + bounds.size.width * rx as f32;
                    let w = (bounds.size.width * rw as f32).max(px(2.0));
                    let y = area_top + row_h * row as f32 + px(8.0);
                    let h = (row_h - px(16.0)).max(px(8.0));
                    // v2: タイムラインは無彩色。選択リージョンだけが signal accent を持つ。
                    let face = if selected {
                        mix_color(tokens.accent_soft, tokens.surface_alt, 0.72)
                    } else {
                        tokens.surface_alt
                    };
                    let edge = if muted {
                        tokens.text_muted
                    } else if selected {
                        tokens.accent
                    } else {
                        tokens.border
                    };
                    let wave_color = if selected || muted {
                        tokens.accent
                    } else {
                        tokens.text_muted
                    };
                    window.paint_quad(fill(
                        Bounds {
                            origin: point(x, y),
                            size: size(w, h),
                        },
                        rgb(face),
                    ));
                    // 中央ゼロ線。
                    window.paint_quad(fill(
                        Bounds {
                            origin: point(x + px(2.0), y + h * 0.5),
                            size: size((w - px(4.0)).max(px(1.0)), px(1.0)),
                        },
                        rgb(mix_color(wave_color, face, 0.45)),
                    ));
                    if peaks.is_empty() {
                        // MIDI クリップ等: 等間隔のブロックで内容の存在を示す。
                        let bar_step = px(7.0);
                        let mut bx = x + px(4.0);
                        let mut n = 0.0_f32;
                        while bx < x + w - px(4.0) {
                            let wave = ((n * 1.7).sin() * 0.18 + 0.34).clamp(0.12, 0.8);
                            let bh = h * wave;
                            window.paint_quad(fill(
                                Bounds {
                                    origin: point(bx, y + (h - bh) * 0.5),
                                    size: size(px(2.0), bh),
                                },
                                rgb(wave_color),
                            ));
                            bx += bar_step;
                            n += 1.0;
                        }
                    } else {
                        // 実波形ピーク: 最大振幅で正規化し、上下対称に描く。
                        let max_abs = peaks
                            .iter()
                            .map(|(mn, mx)| mn.abs().max(mx.abs()))
                            .fold(0.0_f32, f32::max)
                            .max(1e-4);
                        // 縦中央を軸にした対称振幅（DC オフセットや上寄りを避ける）。
                        let center_y = y + h * 0.5;
                        let half = (h * 0.5 - px(2.0)).max(px(2.0));
                        let col_w = (w / peaks.len() as f32).max(px(1.0));
                        let bar_w = (col_w * 0.68).max(px(1.0));
                        for (i, (mn, mx)) in peaks.iter().enumerate() {
                            let cx = x + col_w * (i as f32 + 0.5);
                            let amp = (mn.abs().max(mx.abs()) / max_abs).clamp(0.0, 1.0);
                            let bh = (amp * half * 2.0).max(px(1.2));
                            window.paint_quad(fill(
                                Bounds {
                                    origin: point(cx - bar_w * 0.5, center_y - bh * 0.5),
                                    size: size(bar_w, bh),
                                },
                                rgb(wave_color),
                            ));
                        }
                    }
                    // 枠（上下左右 1px）。選択時は内側 2px のアンバー輪郭。
                    for (ox, oy, ow, oh, color) in [
                        (x, y, w, px(1.0), edge),
                        (x, y + h - px(1.0), w, px(1.0), edge),
                        (x, y, px(1.0), h, edge),
                        (x + w - px(1.0), y, px(1.0), h, edge),
                    ] {
                        window.paint_quad(fill(
                            Bounds {
                                origin: point(ox, oy),
                                size: size(ow.max(px(1.0)), oh.max(px(1.0))),
                            },
                            rgb(color),
                        ));
                    }
                    if selected {
                        let c = tokens.accent;
                        for (ox, oy, ow, oh) in [
                            (x, y, w, px(2.0)),
                            (x, y + h - px(2.0), w, px(2.0)),
                            (x, y, px(2.0), h),
                            (x + w - px(2.0), y, px(2.0), h),
                        ] {
                            window.paint_quad(fill(
                                Bounds {
                                    origin: point(ox, oy),
                                    size: size(ow.max(px(1.0)), oh.max(px(1.0))),
                                },
                                rgb(c),
                            ));
                        }
                    }
                }
                // 再生位置: 2px 線＋上端 7px マーカー（形状で識別）。
                let px_x = bounds.left() + bounds.size.width * playhead_frac;
                window.paint_quad(fill(
                    Bounds {
                        origin: point(px_x, bounds.top()),
                        size: size(px(2.0), bounds.size.height),
                    },
                    rgb(tokens.playhead),
                ));
                let mut marker = PathBuilder::fill();
                marker.move_to(point(px_x - px(4.0), bounds.top()));
                marker.line_to(point(px_x + px(4.0), bounds.top()));
                marker.line_to(point(px_x, bounds.top() + px(8.0)));
                marker.close();
                if let Ok(path) = marker.build() {
                    window.paint_path(path, rgb(tokens.playhead));
                }
            },
        );

        let mut track_rows = div()
            .w(px(dimensions::TIMELINE_TRACK_HEADER_WIDTH))
            .flex()
            .flex_col()
            .flex_none()
            .border_r_1()
            .border_color(rgb(tokens.border))
            .child(
                div()
                    .h(px(dimensions::TIMELINE_RULER_HEIGHT))
                    .flex_none()
                    .px(px(tokens.spacing_sm))
                    .flex()
                    .items_center()
                    .bg(rgb(tokens.surface))
                    .border_b_1()
                    .border_color(rgb(tokens.border))
                    .child(text_label("小節", &tokens, TextKind::Muted)),
            );
        for (idx, track) in tracks.iter().enumerate() {
            let track_id = track.id;
            let name = track.name.clone();
            let muted = track.muted;
            let solo = track.solo;
            let sel = track.selected;
            let gain = track.gain_db;
            let pan = track.pan;
            let state_for_click = state.clone();
            let weak_for_click = weak.clone();
            let msg_for_click = message.clone();
            let bg = if sel {
                tokens.accent_soft
            } else {
                tokens.surface
            };
            let chip_bg = if sel {
                tokens.accent
            } else {
                tokens.surface_alt
            };
            let chip_fg = if sel {
                tokens.on_accent
            } else {
                tokens.text_muted
            };
            let chip_border = if sel { tokens.accent } else { tokens.border };
            let name_click = name.clone();
            let name_mute = name.clone();
            let name_solo = name.clone();
            let row = div()
                .id(("timeline-track-row", idx))
                .aria_label(format!("トラック {} {}", idx + 1, name))
                .aria_selected(sel)
                .cursor_pointer()
                .focusable()
                .flex_1()
                .min_h(px(54.0))
                .px(px(tokens.spacing_sm))
                .py(px(tokens.spacing_xs))
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(3.0))
                .bg(rgb(bg))
                .border_b_1()
                .border_color(rgb(tokens.border))
                .focus_visible(move |style| style.border_2().border_color(rgb(tokens.focus)))
                .text_color(rgb(tokens.text))
                .on_click(move |_ev, _window, cx| {
                    {
                        let mut guard = state_for_click.borrow_mut();
                        let result = if let Some(daw) = guard.daw_state_mut() {
                            daw.select_track(Some(track_id))
                        } else {
                            Err("DAW container not initialized".into())
                        };
                        *msg_for_click.borrow_mut() = match result {
                            Ok(()) => format!("トラック選択: {name_click}"),
                            Err(e) => format!("選択失敗: {e}"),
                        };
                    }
                    let _ = weak_for_click.update(cx, |_, cx| cx.notify());
                })
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(tokens.spacing_sm))
                        .child(
                            div()
                                .size(px(18.0))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(tokens.radius))
                                .bg(rgb(chip_bg))
                                .border_1()
                                .border_color(rgb(chip_border))
                                .font(mono_font())
                                .font_weight(gpui::FontWeight(600.0))
                                .text_size(px(tokens.font_size_sm))
                                .text_color(rgb(chip_fg))
                                .child(format!("{}", idx + 1)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .font(ui_font_weight(if sel { 600.0 } else { 500.0 }))
                                .text_size(px(tokens.font_size))
                                .text_color(rgb(tokens.text))
                                .child(name.clone()),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(tokens.spacing_xs))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .font(mono_font())
                                .text_size(px(tokens.font_size_sm))
                                .text_color(rgb(tokens.text_muted))
                                .child(format!("{gain:+.1} dB  {pan:+.1}")),
                        )
                        .child(
                            div()
                                .id(("tl-mute", idx))
                                .aria_label(format!("ミュート {name}"))
                                .aria_selected(muted)
                                .cursor_pointer()
                                .focusable()
                                .size(px(22.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(tokens.radius))
                                .bg(rgb(if muted {
                                    tokens.accent_soft
                                } else {
                                    tokens.surface
                                }))
                                .border_1()
                                .border_color(rgb(if muted {
                                    tokens.accent
                                } else {
                                    tokens.border
                                }))
                                .font(ui_font_weight(600.0))
                                .text_size(px(tokens.font_size_sm))
                                .text_color(rgb(if muted {
                                    tokens.accent
                                } else {
                                    tokens.text_muted
                                }))
                                .focus_visible(move |style| {
                                    style.border_2().border_color(rgb(tokens.focus))
                                })
                                .child("M")
                                .on_click(daw_action_click!(
                                    state.clone(),
                                    weak.clone(),
                                    message.clone(),
                                    |daw| {
                                        daw.set_track_muted(track_id, !muted)?;
                                        Ok(format!("ミュート: {name_mute}"))
                                    }
                                )),
                        )
                        .child(
                            div()
                                .id(("tl-solo", idx))
                                .aria_label(format!("ソロ {name}"))
                                .aria_selected(solo)
                                .cursor_pointer()
                                .focusable()
                                .size(px(22.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(tokens.radius))
                                .bg(rgb(if solo {
                                    tokens.accent_soft
                                } else {
                                    tokens.surface
                                }))
                                .border_1()
                                .border_color(rgb(if solo { tokens.accent } else { tokens.border }))
                                .font(ui_font_weight(600.0))
                                .text_size(px(tokens.font_size_sm))
                                .text_color(rgb(if solo {
                                    tokens.accent
                                } else {
                                    tokens.text_muted
                                }))
                                .focus_visible(move |style| {
                                    style.border_2().border_color(rgb(tokens.focus))
                                })
                                .child("S")
                                .on_click(daw_action_click!(
                                    state.clone(),
                                    weak.clone(),
                                    message.clone(),
                                    |daw| {
                                        daw.set_track_solo(track_id, !solo)?;
                                        Ok(format!("ソロ: {name_solo}"))
                                    }
                                )),
                        ),
                );
            track_rows = track_rows.child(row);
        }
        if tracks.is_empty() {
            track_rows = track_rows.child(
                div()
                    .flex_1()
                    .px(px(tokens.spacing_sm))
                    .flex()
                    .items_center()
                    .child(text_label("トラックがありません", &tokens, TextKind::Muted)),
            );
        }

        let canvas_area = div()
            .id("daw-timeline-canvas-area")
            .flex_1()
            .h_full()
            .relative()
            .on_mouse_down(gpui::MouseButton::Left, {
                let state = state.clone();
                let weak = weak.clone();
                let bounds = bounds.clone();
                let drag = drag.clone();
                let message = message.clone();
                move |event: &gpui::MouseDownEvent, _window: &mut Window, cx: &mut App| {
                    let Some((bx, by, bw, bh)) = *bounds.borrow() else {
                        return;
                    };
                    let wx = (event.position.x / px(1.0)) as f64;
                    let wy = (event.position.y / px(1.0)) as f64;
                    if wx < bx || wx > bx + bw || wy < by || wy > by + bh {
                        return;
                    }
                    let ruler_h = dimensions::TIMELINE_RULER_HEIGHT as f64;
                    if wy < by + ruler_h {
                        return;
                    }
                    let track_area_h = (bh - ruler_h).max(1.0);
                    let row = (((wy - by - ruler_h) / (track_area_h / row_count as f64)).floor()
                        as usize)
                        .min(row_count.saturating_sub(1));
                    let sample = (((wx - bx) / bw) * total_samples as f64).round() as i64;
                    let mut guard = state.borrow_mut();
                    let outcome: std::result::Result<String, String> =
                        if let Some(daw) = guard.daw_state_mut() {
                            let track_id = daw.timeline_tracks().get(row).map(|t| t.id);
                            let hit = daw.timeline_regions().into_iter().find(|r| {
                                r.track_id == track_id.unwrap_or(kss_core::TrackId(0))
                                    && sample >= r.start_sample
                                    && sample < r.end_sample.max(r.start_sample + 1)
                            });
                            if let Some(region) = hit {
                                let near_right = region.end_sample > region.start_sample
                                    && ((region.end_sample - sample) as f64
                                        / total_samples.max(1) as f64
                                        * bw)
                                        < 10.0;
                                daw.select_region(Some(region.id)).map(|()| {
                                    *drag.borrow_mut() = Some(if near_right {
                                        TimelineDrag::TrimEnd {
                                            region_id: region.id,
                                        }
                                    } else {
                                        TimelineDrag::Move {
                                            region_id: region.id,
                                            grab_offset: sample - region.start_sample,
                                        }
                                    });
                                    format!("リージョン選択: {}", region.name)
                                })
                            } else {
                                daw.select_track(track_id).map(|()| {
                                    *drag.borrow_mut() = None;
                                    "トラック選択".to_string()
                                })
                            }
                        } else {
                            Err("DAW container not initialized".into())
                        };
                    if outcome.is_ok() {
                        guard.notify_daw_edit();
                    }
                    *message.borrow_mut() = match outcome {
                        Ok(s) => s,
                        Err(e) => format!("操作できませんでした: {e}"),
                    };
                    drop(guard);
                    let _ = weak.update(cx, |_, cx| cx.notify());
                }
            })
            .on_mouse_move({
                let state = state.clone();
                let weak = weak.clone();
                let bounds = bounds.clone();
                let drag = drag.clone();
                let message = message.clone();
                move |event: &gpui::MouseMoveEvent, _window: &mut Window, cx: &mut App| {
                    if !event.dragging() {
                        return;
                    }
                    let Some(active) = *drag.borrow() else {
                        return;
                    };
                    let Some((bx, _, bw, _)) = *bounds.borrow() else {
                        return;
                    };
                    let wx = (event.position.x / px(1.0)) as f64;
                    let sample =
                        (((wx.clamp(bx, bx + bw) - bx) / bw) * total_samples as f64).round() as i64;
                    let result: std::result::Result<String, String> = {
                        let mut guard = state.borrow_mut();
                        let result = if let Some(daw) = guard.daw_state_mut() {
                            match active {
                                TimelineDrag::Move {
                                    region_id,
                                    grab_offset,
                                } => {
                                    let start = (sample - grab_offset).max(0);
                                    daw.timeline_regions()
                                        .into_iter()
                                        .find(|r| r.id == region_id)
                                        .ok_or_else(|| "region missing".to_string())
                                        .and_then(|r| {
                                            daw.move_region(
                                                region_id,
                                                r.track_id,
                                                kss_core::SamplePos(start),
                                            )?;
                                            Ok(format!("移動: start={start}"))
                                        })
                                }
                                TimelineDrag::TrimEnd { region_id } => daw
                                    .timeline_regions()
                                    .into_iter()
                                    .find(|r| r.id == region_id)
                                    .ok_or_else(|| "region missing".to_string())
                                    .and_then(|r| {
                                        let len = (sample - r.start_sample).max(1) as u64;
                                        daw.trim_region_end(region_id, len)?;
                                        Ok(format!("末尾トリム: length={len}"))
                                    }),
                            }
                        } else {
                            Err("DAW container not initialized".into())
                        };
                        if result.is_ok() {
                            guard.notify_daw_edit();
                        }
                        result
                    };
                    *message.borrow_mut() = match result {
                        Ok(s) => s,
                        Err(e) => format!("編集できませんでした: {e}"),
                    };
                    let _ = weak.update(cx, |_, cx| cx.notify());
                }
            })
            .on_mouse_up(gpui::MouseButton::Left, {
                let drag = drag.clone();
                move |_: &gpui::MouseUpEvent, _: &mut Window, _: &mut App| {
                    *drag.borrow_mut() = None;
                }
            })
            .on_mouse_up_out(gpui::MouseButton::Left, {
                let drag = drag.clone();
                move |_: &gpui::MouseUpEvent, _: &mut Window, _: &mut App| {
                    *drag.borrow_mut() = None;
                }
            })
            .child(timeline_canvas.size_full())
            .when(empty_lane_messages.iter().any(|m| m.is_some()), |this| {
                let mut overlay = div()
                    .absolute()
                    .top(px(dimensions::TIMELINE_RULER_HEIGHT))
                    .left(px(0.0))
                    .right(px(0.0))
                    .bottom(px(0.0))
                    .flex()
                    .flex_col();
                for msg in &empty_lane_messages {
                    let mut row = div().flex_1().flex().items_center().justify_center();
                    if let Some(m) = msg {
                        row = row.child(text_label(m.clone(), &tokens, TextKind::Muted));
                    }
                    overlay = overlay.child(row);
                }
                this.child(overlay)
            });

        let err = {
            let guard = self.state.borrow();
            if let Some(daw) = guard.daw_state() {
                daw.last_error().map(str::to_string)
            } else {
                Some("DAW コンテナ未初期化".into())
            }
        };
        let sep = || {
            div()
                .w(px(1.0))
                .h(px(18.0))
                .flex_none()
                .mx(px(tokens.spacing_xs))
                .bg(rgb(tokens.border))
        };
        let toolbar1 = div()
            .w_full()
            .min_h(px(dimensions::TOOLBAR_HEIGHT))
            .px(px(tokens.spacing_md))
            .py(px(tokens.spacing_xs))
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(2.0))
            .border_b_1()
            .border_color(rgb(tokens.border))
            .child(compact_tool_button(
                "tl-open-wav",
                "WAV追加",
                &tokens,
                false,
                open_file_click!(
                    state.clone(),
                    weak.clone(),
                    self.message.clone(),
                    "WAVファイルをタイムラインへ追加",
                    |s: &mut ShellState, p: &std::path::Path| s.open_daw_wav_file(p)
                ),
            ))
            .child(compact_tool_button(
                "tl-add-track",
                "トラック+",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "daw.add_track"),
            ))
            .child(compact_tool_button(
                "tl-delete-track",
                "トラック−",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "daw.delete_track"),
            ))
            .child(sep())
            .child(compact_tool_button(
                "tl-split",
                "分割",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "daw.split_region"),
            ))
            .child(compact_tool_button(
                "tl-trim-end",
                "末尾トリム",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "daw.trim_region_end"),
            ))
            .child(compact_tool_button(
                "tl-delete-region",
                "削除",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "daw.delete_region"),
            ))
            .child(sep())
            .child(compact_tool_button(
                "tl-nudge-left",
                "←移動",
                &tokens,
                false,
                daw_action_click!(state.clone(), weak.clone(), self.message, |daw| {
                    let id = daw.selected_region().ok_or("no region selected")?;
                    daw.nudge_region(id, -1_000)?;
                    Ok("リージョンを左へ移動".into())
                }),
            ))
            .child(compact_tool_button(
                "tl-nudge-right",
                "→移動",
                &tokens,
                false,
                daw_action_click!(state.clone(), weak.clone(), self.message, |daw| {
                    let id = daw.selected_region().ok_or("no region selected")?;
                    daw.nudge_region(id, 1_000)?;
                    Ok("リージョンを右へ移動".into())
                }),
            ))
            .child(sep())
            .child(compact_tool_button(
                "tl-export-mix",
                "ミックスWAV書出",
                &tokens,
                false,
                save_file_click!(
                    state.clone(),
                    weak.clone(),
                    self.message.clone(),
                    "mix.wav",
                    |s: &mut ShellState, p: &std::path::Path| s.export_daw_mix_file(p)
                ),
            ));

        let msg = self.message.borrow().clone();
        div()
            .id("daw-timeline-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(tokens.background))
            .font(ui_font())
            .text_color(rgb(tokens.text))
            .child(toolbar1)
            .when_some(err, |this, e| {
                this.child(
                    div()
                        .w_full()
                        .px(px(tokens.spacing_md))
                        .pt(px(tokens.spacing_xs))
                        .child(banner(BannerKind::Danger, e, &tokens)),
                )
            })
            .when(!msg.is_empty(), |this| {
                this.child(
                    div()
                        .w_full()
                        .px(px(tokens.spacing_md))
                        .py(px(tokens.spacing_xs))
                        .child(text_label(msg, &tokens, TextKind::Muted)),
                )
            })
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h(px(120.0))
                    .flex()
                    .flex_row()
                    .items_stretch()
                    .child(track_rows)
                    .child(canvas_area),
            )
    }
}

/// DAW ミキサー（Inspector）。トラック音量・パン・ミュート・ソロ・名前とマスターバス。
pub struct DawMixerPanel {
    state: SharedState,
    message: Rc<RefCell<String>>,
    focus_handle: FocusHandle,
    name_input: Entity<InputState>,
}

impl DawMixerPanel {
    fn new(state: SharedState, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name_input = cx.new(|cx| InputState::new(window, cx).placeholder("トラック名"));
        Self {
            state,
            message: Rc::new(RefCell::new(String::new())),
            focus_handle: cx.focus_handle(),
            name_input,
        }
    }
}

impl EventEmitter<PanelEvent> for DawMixerPanel {}

impl Focusable for DawMixerPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for DawMixerPanel {
    fn panel_name(&self) -> &'static str {
        "DawMixerPanel"
    }
}

impl Panel for DawMixerPanel {
    fn tab_name(&self, _cx: &App) -> Option<gpui::SharedString> {
        Some("ミキサー".into())
    }
    fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        "ミキサー"
    }
}

impl Render for DawMixerPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (tokens, tracks, master_gain, playing) = {
            let guard = self.state.borrow();
            let tokens = ThemeTokens::for_theme(guard.theme());
            let (tracks, master) = match guard.daw_state() {
                Some(daw) => (daw.timeline_tracks(), daw.master_gain_db()),
                None => (Vec::new(), 0.0),
            };
            let playing = guard.host().transport().playing;
            (tokens, tracks, master, playing)
        };
        let weak = cx.weak_entity();
        let state = self.state.clone();
        let message = self.message.clone();

        let mut track_list = div().w_full().flex().flex_col();
        for (idx, track) in tracks.iter().enumerate() {
            let track_id = track.id;
            let name = track.name.clone();
            let gain = track.gain_db;
            let pan = track.pan;
            let muted = track.muted;
            let solo = track.solo;
            let selected = track.selected;
            let state_click = state.clone();
            let weak_click = weak.clone();
            let msg_click = message.clone();
            let input_click = self.name_input.clone();
            let name_for_input = name.clone();
            let name_click = name.clone();
            let bg = if selected {
                tokens.accent_soft
            } else {
                tokens.surface
            };
            let chip_bg = if selected {
                tokens.accent
            } else {
                tokens.surface_alt
            };
            let chip_fg = if selected {
                tokens.on_accent
            } else {
                tokens.text_muted
            };
            let chip_border = if selected {
                tokens.accent
            } else {
                tokens.border
            };
            let flag_text = match (muted, solo) {
                (true, true) => "M S",
                (true, false) => "M",
                (false, true) => "S",
                (false, false) => "",
            };
            let row = div()
                .w_full()
                .id(("mixer-track-row", idx))
                .aria_label(format!("トラック {}", name))
                .aria_selected(selected)
                .cursor_pointer()
                .focusable()
                .h(px(34.0))
                .px(px(tokens.spacing_sm))
                .flex()
                .items_center()
                .gap(px(tokens.spacing_sm))
                .bg(rgb(bg))
                .border_b_1()
                .border_color(rgb(tokens.border))
                .focus_visible(move |style| style.border_2().border_color(rgb(tokens.focus)))
                .font(ui_font_weight(if selected { 600.0 } else { 500.0 }))
                .text_size(px(tokens.font_size))
                .text_color(rgb(tokens.text))
                .on_click(move |_ev, window, cx| {
                    {
                        let mut guard = state_click.borrow_mut();
                        if let Some(daw) = guard.daw_state_mut() {
                            let _ = daw.select_track(Some(track_id));
                        }
                    }
                    input_click.update(cx, |st, cx| {
                        st.set_value(name_for_input.clone(), window, cx);
                    });
                    *msg_click.borrow_mut() = format!("トラック選択: {name_click}");
                    let _ = weak_click.update(cx, |_, cx| cx.notify());
                })
                .child(
                    div()
                        .size(px(18.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(tokens.radius))
                        .bg(rgb(chip_bg))
                        .border_1()
                        .border_color(rgb(chip_border))
                        .font(mono_font())
                        .font_weight(gpui::FontWeight(600.0))
                        .text_size(px(tokens.font_size_sm))
                        .text_color(rgb(chip_fg))
                        .child(format!("{}", idx + 1)),
                )
                .child(div().flex_1().min_w(px(0.0)).overflow_hidden().child(name))
                .when(!flag_text.is_empty(), |this| {
                    this.child(
                        div()
                            .flex_none()
                            .font(ui_font_weight(600.0))
                            .text_size(px(tokens.font_size_sm))
                            .text_color(rgb(tokens.accent))
                            .child(flag_text),
                    )
                })
                .child(
                    div()
                        .flex_none()
                        .font(mono_font())
                        .text_size(px(tokens.font_size_sm))
                        .text_color(rgb(tokens.text_muted))
                        .child(format!("{gain:+.1} dB  {pan:+.1}")),
                );
            track_list = track_list.child(row);
        }
        if tracks.is_empty() {
            track_list = track_list.child(empty_state(
                "トラックがありません",
                "トラック追加、または WAV 追加から始めます。",
                &tokens,
            ));
        }

        let control_row = |children: Vec<gpui::Stateful<gpui::Div>>| {
            let mut r = div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(tokens.spacing_xs));
            for c in children {
                r = r.child(c);
            }
            r
        };
        let track_controls = control_row(vec![
            compact_tool_button(
                "mix-add-track",
                "追加",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "daw.add_track"),
            ),
            compact_tool_button(
                "mix-delete-track",
                "削除",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "daw.delete_track"),
            ),
            compact_tool_button(
                "mix-mute",
                "ミュート",
                &tokens,
                tracks.iter().any(|t| t.selected && t.muted),
                command_click!(state.clone(), weak.clone(), "daw.toggle_mute"),
            ),
            compact_tool_button(
                "mix-solo",
                "ソロ",
                &tokens,
                tracks.iter().any(|t| t.selected && t.solo),
                command_click!(state.clone(), weak.clone(), "daw.toggle_solo"),
            ),
        ]);
        let gain_controls = control_row(vec![
            compact_tool_button(
                "mix-gain-down",
                "音量−",
                &tokens,
                false,
                daw_action_click!(state.clone(), weak.clone(), self.message, |daw| {
                    let id = daw.selected_track().ok_or("no track selected")?;
                    let (gain, pan) = {
                        let t = daw.document().track(id).ok_or("track missing")?;
                        (t.gain_db(), t.pan())
                    };
                    let next = (gain - 1.0).max(-96.0);
                    daw.set_track_mix(id, next, pan)?;
                    Ok(format!("音量: {next:.1} dB"))
                }),
            ),
            compact_tool_button(
                "mix-gain-up",
                "音量+",
                &tokens,
                false,
                daw_action_click!(state.clone(), weak.clone(), self.message, |daw| {
                    let id = daw.selected_track().ok_or("no track selected")?;
                    let (gain, pan) = {
                        let t = daw.document().track(id).ok_or("track missing")?;
                        (t.gain_db(), t.pan())
                    };
                    let next = (gain + 1.0).min(24.0);
                    daw.set_track_mix(id, next, pan)?;
                    Ok(format!("音量: {next:.1} dB"))
                }),
            ),
            compact_tool_button(
                "mix-pan-left",
                "パン−",
                &tokens,
                false,
                daw_action_click!(state.clone(), weak.clone(), self.message, |daw| {
                    let id = daw.selected_track().ok_or("no track selected")?;
                    let (gain, pan0) = {
                        let t = daw.document().track(id).ok_or("track missing")?;
                        (t.gain_db(), t.pan())
                    };
                    let pan = (pan0 - 0.1).max(-1.0);
                    daw.set_track_mix(id, gain, pan)?;
                    Ok(format!("パン: {pan:+.1}"))
                }),
            ),
            compact_tool_button(
                "mix-pan-center",
                "中央",
                &tokens,
                false,
                daw_action_click!(state.clone(), weak.clone(), self.message, |daw| {
                    let id = daw.selected_track().ok_or("no track selected")?;
                    let gain = {
                        let t = daw.document().track(id).ok_or("track missing")?;
                        t.gain_db()
                    };
                    daw.set_track_mix(id, gain, 0.0)?;
                    Ok("パン: 中央".into())
                }),
            ),
            compact_tool_button(
                "mix-pan-right",
                "パン+",
                &tokens,
                false,
                daw_action_click!(state.clone(), weak.clone(), self.message, |daw| {
                    let id = daw.selected_track().ok_or("no track selected")?;
                    let (gain, pan0) = {
                        let t = daw.document().track(id).ok_or("track missing")?;
                        (t.gain_db(), t.pan())
                    };
                    let pan = (pan0 + 0.1).min(1.0);
                    daw.set_track_mix(id, gain, pan)?;
                    Ok(format!("パン: {pan:+.1}"))
                }),
            ),
        ]);

        let apply_name = {
            let state = state.clone();
            let weak = weak.clone();
            let message = message.clone();
            let input = self.name_input.clone();
            move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                let name = input.read(cx).value().to_string();
                let result: std::result::Result<String, String> = if name.trim().is_empty() {
                    Err("トラック名が空です".into())
                } else {
                    let mut guard = state.borrow_mut();
                    let result = if let Some(daw) = guard.daw_state_mut() {
                        daw.selected_track()
                            .ok_or_else(|| "no track selected".to_string())
                            .and_then(|id| {
                                daw.rename_track(id, name.trim())
                                    .map(|()| format!("トラック名を変更: {}", name.trim()))
                            })
                    } else {
                        Err("DAW コンテナが初期化されていません".into())
                    };
                    if result.is_ok() {
                        guard.notify_daw_edit();
                    }
                    result
                };
                *message.borrow_mut() = match result {
                    Ok(s) => s,
                    Err(e) => format!("操作できませんでした: {e}"),
                };
                let _ = weak.update(cx, |_, cx| cx.notify());
            }
        };

        let input_element = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(tokens.spacing_sm))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(Input::new(&self.name_input)),
            )
            .child(compact_tool_button(
                "mix-apply-name",
                "名前適用",
                &tokens,
                false,
                apply_name,
            ));

        let master_frac = ((master_gain.clamp(-60.0, 24.0) + 60.0) / 84.0) as f32;
        let meter_cells = 16_usize;
        let lit = ((master_frac * meter_cells as f32).round() as usize).clamp(1, meter_cells);
        let mut meter = div().w_full().flex().flex_row().gap(px(2.0)).h(px(5.0));
        for i in 0..meter_cells {
            let on = i < lit;
            let color = if on && playing {
                tokens.accent
            } else if on {
                tokens.text_muted
            } else {
                tokens.border
            };
            meter = meter.child(
                div()
                    .flex_1()
                    .h(px(5.0))
                    .rounded(px(tokens.radius_pill))
                    .bg(rgb(color)),
            );
        }
        let master_controls = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(tokens.spacing_xs))
            .child(compact_tool_button(
                "mix-master-down",
                "−1dB",
                &tokens,
                false,
                daw_action_click!(state.clone(), weak.clone(), self.message, |daw| {
                    let next = (daw.master_gain_db() - 1.0).max(-96.0);
                    daw.set_master_gain(next)?;
                    Ok(format!("マスター: {next:.1} dB"))
                }),
            ))
            .child(compact_tool_button(
                "mix-master-up",
                "+1dB",
                &tokens,
                false,
                daw_action_click!(state.clone(), weak.clone(), self.message, |daw| {
                    let next = (daw.master_gain_db() + 1.0).min(24.0);
                    daw.set_master_gain(next)?;
                    Ok(format!("マスター: {next:.1} dB"))
                }),
            ))
            .child(compact_tool_button(
                "mix-master-reset",
                "0dB",
                &tokens,
                false,
                daw_action_click!(state.clone(), weak.clone(), self.message, |daw| {
                    daw.set_master_gain(0.0)?;
                    Ok("マスター: 0.0 dB".into())
                }),
            ));
        let master_strip = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(tokens.spacing_xs))
            .p(px(tokens.spacing_sm))
            .rounded(px(tokens.radius_panel))
            .bg(rgb(tokens.surface))
            .border_1()
            .border_color(rgb(tokens.border))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_baseline()
                    .justify_between()
                    .child(text_label("マスターバス", &tokens, TextKind::Muted))
                    .child(
                        div()
                            .font(display_font())
                            .text_size(px(tokens.font_size_l))
                            .line_height(relative(1.0))
                            .text_color(rgb(tokens.text))
                            .child(format!("{master_gain:+.1} dB")),
                    ),
            )
            .child(meter)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(tokens.spacing_sm))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .justify_center()
                            .gap(px(tokens.spacing_xs))
                            .child(
                                div()
                                    .w_full()
                                    .h(px(4.0))
                                    .rounded(px(tokens.radius_pill))
                                    .bg(rgb(tokens.border))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(master_frac.clamp(0.0, 1.0)))
                                            .rounded(px(tokens.radius_pill))
                                            .bg(rgb(tokens.accent)),
                                    ),
                            )
                            .child(
                                div()
                                    .font(ui_font_weight(600.0))
                                    .text_size(px(tokens.font_size_sm))
                                    .text_color(rgb(tokens.accent))
                                    .child(if playing { "再生中" } else { "停止中" }),
                            ),
                    )
                    .child(master_controls),
            );

        let msg = self.message.borrow().clone();
        div()
            .id("daw-mixer-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(tokens.surface))
            .font(ui_font())
            .text_color(rgb(tokens.text))
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h(px(0.0))
                    .px(px(tokens.spacing_md))
                    .py(px(tokens.spacing_sm))
                    .flex()
                    .flex_col()
                    .gap(px(tokens.spacing_sm))
                    .child(master_strip)
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .rounded(px(tokens.radius_panel))
                            .bg(rgb(tokens.surface))
                            .border_1()
                            .border_color(rgb(tokens.border))
                            .overflow_hidden()
                            .child(track_list),
                    )
                    .child(input_element)
                    .child(track_controls)
                    .child(gain_controls)
                    .child(div().w_full().flex().flex_row().justify_end().child(
                        compact_tool_button(
                            "mix-export",
                            "ミックスWAV書出",
                            &tokens,
                            false,
                            save_file_click!(
                                state.clone(),
                                weak.clone(),
                                self.message.clone(),
                                "mix.wav",
                                |s: &mut ShellState, p: &std::path::Path| s.export_daw_mix_file(p)
                            ),
                        ),
                    ))
                    .when(!msg.is_empty(), |this| {
                        this.child(text_label(msg, &tokens, TextKind::Muted))
                    }),
            )
    }
}

const PIANO_ROLL_MIN_PITCH: u8 = 36;
const PIANO_ROLL_MAX_PITCH: u8 = 84;
type TimelineRegionRow = (f64, f64, usize, bool, bool, Vec<(f32, f32)>);

const PIANO_ROLL_VIEW_WIDTH: f64 = 960.0;
const PIANO_ROLL_VIEW_HEIGHT: f64 = 300.0;

/// ピアノロールパネル（Center）。
///
/// ノート一覧と選択状態は `ShellState::daw_state()` から読み、
/// 矩形写像は `kss-container-daw` の `layout_notes` / `PianoRollViewport` に委譲する。
pub struct DawPianoRollPanel {
    state: SharedState,
    focus_handle: FocusHandle,
}

impl DawPianoRollPanel {
    fn new(state: SharedState, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            state,
            focus_handle: cx.focus_handle(),
        }
    }
}

impl EventEmitter<PanelEvent> for DawPianoRollPanel {}

impl Focusable for DawPianoRollPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for DawPianoRollPanel {
    fn panel_name(&self) -> &'static str {
        "DawPianoRollPanel"
    }
}

impl Panel for DawPianoRollPanel {
    fn tab_name(&self, _cx: &App) -> Option<gpui::SharedString> {
        Some("ピアノロール".into())
    }
    fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        "ピアノロール"
    }
}

impl Render for DawPianoRollPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (tokens, lines, rects, selected_note, max_tick, notes_empty) = {
            let guard = self.state.borrow();
            let tokens = ThemeTokens::for_theme(guard.theme());
            let mut lines = Vec::new();
            let mut rects = Vec::new();
            let mut selected_note = None;
            let mut max_tick = 1_920_i64;
            let mut notes_empty = true;
            if let Some(daw) = guard.daw_state() {
                let notes = daw.notes();
                notes_empty = notes.is_empty();
                selected_note = daw.selected_note();
                let max_end = notes.iter().map(|n| n.end_tick().get()).max().unwrap_or(0);
                max_tick = ((max_end + 480).max(1_920) + 479) / 480 * 480;
                let viewport = PianoRollViewport {
                    min_tick: 0,
                    max_tick,
                    min_pitch: PIANO_ROLL_MIN_PITCH,
                    max_pitch: PIANO_ROLL_MAX_PITCH,
                    width: PIANO_ROLL_VIEW_WIDTH,
                    height: PIANO_ROLL_VIEW_HEIGHT,
                };
                rects = layout_notes(&notes, &viewport);
                lines.push(format!(
                    "ノート {} / 選択 {} / 表示 {}",
                    notes.len(),
                    selected_note
                        .map(|id| id.as_u64().to_string())
                        .unwrap_or_else(|| "なし".into()),
                    rects.len()
                ));
                lines.push(format!(
                    "Undo可 {} / Redo可 {}",
                    daw.can_undo(),
                    daw.can_redo()
                ));
                if let Some(err) = daw.last_error() {
                    lines.push(format!("エラー: {err}"));
                }
            } else {
                lines.push("DAW コンテナ未初期化".into());
            }
            (tokens, lines, rects, selected_note, max_tick, notes_empty)
        };
        let weak = cx.weak_entity();
        let state = self.state.clone();
        let canvas_tokens = tokens;
        let canvas_rects = rects;
        let canvas_selected = selected_note;
        let canvas_max_tick = max_tick;
        let piano_canvas = canvas(
            move |_bounds, _window, _cx| {
                (
                    canvas_rects,
                    canvas_selected,
                    canvas_max_tick,
                    canvas_tokens,
                )
            },
            move |bounds, (rects, selected, max_tick, tokens), window, _cx| {
                window.paint_quad(fill(bounds, rgb(tokens.background)));
                let rows = (PIANO_ROLL_MAX_PITCH - PIANO_ROLL_MIN_PITCH + 1) as f32;
                for pitch in PIANO_ROLL_MIN_PITCH..=PIANO_ROLL_MAX_PITCH {
                    // 黒鍵行を背景より一段暗い面で塗って音高の目安にする。
                    if matches!(pitch % 12, 1 | 3 | 6 | 8 | 10) {
                        let row_from_top = (PIANO_ROLL_MAX_PITCH - pitch) as f32;
                        let y = bounds.top() + bounds.size.height * (row_from_top / rows);
                        let height = bounds.size.height * (1.0 / rows);
                        window.paint_quad(fill(
                            Bounds {
                                origin: point(bounds.left(), y),
                                size: size(bounds.size.width, height),
                            },
                            rgb(tokens.surface_alt),
                        ));
                    }
                }
                // 480 tick ごとの縦罫線（小節頭 1920 tick は太く）。
                let span = max_tick.max(1) as f32;
                let mut tick = 0_i64;
                while tick <= max_tick {
                    let x = bounds.left() + bounds.size.width * (tick as f32 / span);
                    let thickness = if tick % 1_920 == 0 { px(2.0) } else { px(1.0) };
                    window.paint_quad(fill(
                        Bounds {
                            origin: point(x, bounds.top()),
                            size: size(thickness, bounds.size.height),
                        },
                        rgb(tokens.border),
                    ));
                    tick += 480;
                }
                // ノート矩形（layout_notes の論理座標をキャンバスへ拡縮）。
                for rect in rects.iter() {
                    let x = bounds.left()
                        + bounds.size.width * ((rect.x / PIANO_ROLL_VIEW_WIDTH) as f32);
                    let y = bounds.top()
                        + bounds.size.height * ((rect.y / PIANO_ROLL_VIEW_HEIGHT) as f32);
                    let width = (bounds.size.width * ((rect.width / PIANO_ROLL_VIEW_WIDTH) as f32))
                        .max(px(2.0));
                    let height = (bounds.size.height
                        * ((rect.height / PIANO_ROLL_VIEW_HEIGHT) as f32))
                        .max(px(2.0));
                    let color = if selected == Some(rect.id) {
                        tokens.accent
                    } else {
                        tokens.playhead
                    };
                    window.paint_quad(fill(
                        Bounds {
                            origin: point(x, y),
                            size: size(width, height),
                        },
                        rgb(color),
                    ));
                }
            },
        );
        let mut body = div()
            .px(px(tokens.spacing_md))
            .py(px(tokens.spacing_sm))
            .flex()
            .flex_col()
            .gap(px(tokens.spacing_xs));
        for line in lines {
            body = body.child(text_label(line, &tokens, TextKind::Body));
        }
        let buttons = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(tokens.spacing_sm))
            .child(compact_tool_button(
                "daw-add-note",
                "ノート追加",
                &tokens,
                false,
                command_click!(state, weak, "daw.add_note"),
            ))
            .child(compact_tool_button(
                "daw-delete-note",
                "ノート削除",
                &tokens,
                false,
                command_click!(state, weak, "daw.delete_note"),
            ))
            .child(compact_tool_button(
                "daw-undo",
                "元に戻す",
                &tokens,
                false,
                command_click!(state, weak, "daw.undo"),
            ))
            .child(compact_tool_button(
                "daw-redo",
                "やり直し",
                &tokens,
                false,
                command_click!(state, weak, "daw.redo"),
            ));
        div()
            .id("daw-piano-roll-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(tokens.background))
            .font(ui_font())
            .text_color(rgb(tokens.text))
            .child(div().px(px(tokens.spacing_md)).pt_2().child(buttons))
            .child(body)
            .child(div().flex_1().min_h(px(180.0)).child(if notes_empty {
                empty_state(
                    "ピアノロールにノートがありません",
                    "「ノート追加」または MIDI インポートから開始します。",
                    &tokens,
                )
            } else {
                div().size_full().child(piano_canvas)
            }))
            .child(div().px(px(tokens.spacing_md)).pb_2().child(text_label(
                "ノートは DAW コマンド経由で編集され、Undo/Redo できます。",
                &tokens,
                TextKind::Muted,
            )))
    }
}

type ParamsCache = Rc<RefCell<(Option<PluginId>, Vec<PluginParameterInfo>, Option<String>)>>;
type ProgramsCache = Rc<RefCell<(Option<PluginId>, Option<PluginProgramsInfo>, Option<String>)>>;
type PresetsCache = Rc<RefCell<(bool, Result<Vec<crate::preset::PluginPreset>, String>)>>;
type PluginCardRow = (PluginId, String, String, String, String, usize, Option<u64>);
type ProgramsSnapshot = Option<(
    usize,
    usize,
    i32,
    String,
    Vec<kss_container_daw::PluginProgram>,
    Option<String>,
)>;

/// Score ファイルメニューを閉じるべきか（Esc もしくはメニュー外クリック）。
fn score_menu_should_close(open: bool, key: Option<&str>, outside_click: bool) -> bool {
    open && (key == Some("escape") || outside_click)
}

/// ビジー状態で progress_bar に渡す進捗値（未ビジーは None）。
fn busy_progress_fraction(busy: bool) -> Option<f32> {
    busy.then_some(0.45)
}

/// 空トラックのレーンに表示するプレースホルダ文言。
fn empty_lane_placeholder(name: &str, has_regions: bool) -> Option<&'static str> {
    if has_regions {
        return None;
    }
    if name.to_lowercase().contains("piano") || name.contains("ピアノ") {
        Some("ピアノロールにノートがありません（音符追加 / MIDI インポート）")
    } else {
        Some("リージョンがありません")
    }
}

/// VST3 Inspector の主要セクション順（パラメータ一覧より前にプログラム/プリセット）。
#[cfg(test)]
pub(crate) const PLUGIN_SECTION_ORDER: [&str; 5] =
    ["load", "chain", "program", "preset", "parameter"];

/// パラメータ名はハード切り詰めせず、表示側の truncate/ellipsis に委ねる。
fn parameter_title_for_display(title: &str) -> &str {
    title
}

/// プラグインラックパネル（Inspector）。VST3 読込・パラメータ・プログラム・プリセット・エディタ。
pub struct DawPluginRackPanel {
    state: SharedState,
    message: Rc<RefCell<String>>,
    busy: Rc<Cell<bool>>,
    vst3_path_input: Entity<InputState>,
    vst3_path_sync: Rc<Cell<bool>>,
    param_key_input: Entity<InputState>,
    param_value_input: Entity<InputState>,
    param_filter_input: Entity<InputState>,
    param_norm_input: Entity<InputState>,
    preset_name_input: Entity<InputState>,
    program_index_input: Entity<InputState>,
    selected_param: Rc<Cell<Option<u32>>>,
    selected_list_index: Rc<Cell<usize>>,
    params_cache: ParamsCache,
    param_strings: Rc<RefCell<HashMap<u32, String>>>,
    reload_params: Rc<Cell<bool>>,
    programs_cache: ProgramsCache,
    presets_cache: PresetsCache,
    presets_dirty: Rc<Cell<bool>>,
    focus_handle: FocusHandle,
}

impl DawPluginRackPanel {
    fn new(state: SharedState, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let initial_path = state.borrow().vst3_plugin_path().to_string();
        let vst3_path_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("/path/to/plugin.vst3"));
        vst3_path_input.update(cx, |input, cx| {
            input.set_value(initial_path, window, cx);
        });
        let param_key_input = cx.new(|cx| InputState::new(window, cx).placeholder("キー"));
        let param_value_input = cx.new(|cx| InputState::new(window, cx).placeholder("値"));
        let param_filter_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("検索 (名前 / ID)"));
        let param_norm_input = cx.new(|cx| InputState::new(window, cx).placeholder("0.0–1.0"));
        let preset_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("プリセット名"));
        let program_index_input = cx.new(|cx| InputState::new(window, cx).placeholder("番号"));
        program_index_input.update(cx, |input, cx| {
            input.set_value("0", window, cx);
        });
        Self {
            state,
            message: Rc::new(RefCell::new(String::new())),
            busy: Rc::new(Cell::new(false)),
            vst3_path_input,
            vst3_path_sync: Rc::new(Cell::new(false)),
            param_key_input,
            param_value_input,
            param_filter_input,
            param_norm_input,
            preset_name_input,
            program_index_input,
            selected_param: Rc::new(Cell::new(None)),
            selected_list_index: Rc::new(Cell::new(0)),
            params_cache: Rc::new(RefCell::new((None, Vec::new(), None))),
            param_strings: Rc::new(RefCell::new(HashMap::new())),
            reload_params: Rc::new(Cell::new(true)),
            programs_cache: Rc::new(RefCell::new((None, None, None))),
            presets_cache: Rc::new(RefCell::new((false, Ok(Vec::new())))),
            presets_dirty: Rc::new(Cell::new(true)),
            focus_handle: cx.focus_handle(),
        }
    }
}

impl EventEmitter<PanelEvent> for DawPluginRackPanel {}

impl Focusable for DawPluginRackPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for DawPluginRackPanel {
    fn panel_name(&self) -> &'static str {
        "DawPluginRackPanel"
    }
}

impl Panel for DawPluginRackPanel {
    fn tab_name(&self, _cx: &App) -> Option<gpui::SharedString> {
        Some("プラグイン".into())
    }
    fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        "プラグイン"
    }
}

impl Render for DawPluginRackPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // OS 選択ダイアログ→非同期で更新されたパスを入力欄へ反映する。
        if self.vst3_path_sync.get() {
            let current = self.state.borrow().vst3_plugin_path().to_string();
            self.vst3_path_input.update(cx, |input, cx| {
                input.set_value(current, window, cx);
            });
            self.vst3_path_sync.set(false);
        }

        // 対象はチェーン末尾のプラグイン（既存の操作対象と一貫）。
        let target = {
            let guard = self.state.borrow();
            guard.daw_state().and_then(|d| {
                d.plugin_chain().last().copied().map(|id| {
                    let desc = d.plugin_host().descriptor(id).cloned();
                    (id, desc)
                })
            })
        };
        let target_id = target.as_ref().map(|(id, _)| *id);
        let target_desc_id = target
            .as_ref()
            .and_then(|(_, d)| d.as_ref())
            .map(|d| d.id.clone());

        // パラメータ / プログラムのキャッシュを対象変更・再読込フラグで更新する。
        let prev_target = self.params_cache.borrow().0;
        let prev_program_target = self.programs_cache.borrow().0;
        let reload = self.reload_params.replace(false);
        let target_changed = target_id != prev_target || target_id != prev_program_target;
        if target_changed || reload {
            if target_changed {
                self.selected_param.set(None);
                self.selected_list_index.set(0);
                self.param_strings.borrow_mut().clear();
                self.param_filter_input
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.program_index_input
                    .update(cx, |input, cx| input.set_value("0", window, cx));
            } else {
                self.param_strings.borrow_mut().clear();
            }
            if let Some(id) = target_id {
                let params_res = self.state.borrow_mut().plugin_parameter_list(id);
                let programs_res = self.state.borrow_mut().plugin_program_list(id);
                let (params_vec, params_err) = match params_res {
                    Ok(v) => (v, None),
                    Err(e) => (Vec::new(), Some(e)),
                };
                *self.params_cache.borrow_mut() = (Some(id), params_vec, params_err);
                let (programs_opt, programs_err) = match programs_res {
                    Ok(v) => (Some(v), None),
                    Err(e) => (None, Some(e)),
                };
                *self.programs_cache.borrow_mut() = (Some(id), programs_opt, programs_err);
            } else {
                *self.params_cache.borrow_mut() = (None, Vec::new(), None);
                *self.programs_cache.borrow_mut() = (None, None, None);
            }
        }

        // ユーザープリセット一覧（破損はエラー表示して既存状態を保持）。
        if self.presets_dirty.get() || !self.presets_cache.borrow().0 {
            let loaded = crate::preset::list_presets();
            *self.presets_cache.borrow_mut() = (true, loaded);
            self.presets_dirty.set(false);
        }

        let filter = self
            .param_filter_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let selected_param_id = self.selected_param.get();
        let mut params_error: Option<String> = None;
        let mut params_total = 0usize;
        let mut params_filtered = 0usize;
        let mut visible_params: Vec<PluginParameterInfo> = Vec::new();
        let mut special_params: Vec<(u32, String, f64)> = Vec::new();
        let mut selected_snapshot: Option<(u32, String, String, f64, f64, bool)> = None;
        let mut all_for_selected: Option<PluginParameterInfo> = None;
        {
            let cache = self.params_cache.borrow();
            if cache.0 == target_id {
                params_error = cache.2.clone();
                let all = &cache.1;
                params_total = all.len();
                for p in all {
                    if p.is_program_change() || p.is_bypass() {
                        if special_params.len() < 8 {
                            let short: String =
                                format!("{}…", p.title.chars().take(13).collect::<String>());
                            special_params.push((p.id, short, p.current_normalized));
                        }
                        continue;
                    }
                    if p.is_hidden() {
                        continue;
                    }
                    let matches = filter.is_empty()
                        || p.title.to_lowercase().contains(&filter)
                        || p.short_title.to_lowercase().contains(&filter)
                        || p.id.to_string().contains(&filter);
                    if matches {
                        params_filtered += 1;
                        if visible_params.len() < 48 {
                            visible_params.push(p.clone());
                        }
                    }
                }
                if let Some(pid) = selected_param_id
                    && let Some(p) = all.iter().find(|p| p.id == pid)
                {
                    all_for_selected = Some(p.clone());
                }
            }
        }
        // 表示中の最大 48 件だけ parameter_string を遅延取得（2625 件でも重くしない）。
        let missing_strings: Vec<u32> = {
            let known = self.param_strings.borrow();
            visible_params
                .iter()
                .filter(|p| !known.contains_key(&p.id))
                .map(|p| p.id)
                .collect()
        };
        if !missing_strings.is_empty()
            && let Some(id) = target_id
        {
            let mut strings = self.param_strings.borrow_mut();
            let mut st = self.state.borrow_mut();
            for pid in missing_strings {
                if let Ok(s) = st.plugin_parameter_string(id, pid) {
                    strings.insert(pid, s);
                }
            }
        }
        if let Some(p) = &all_for_selected {
            let display = self
                .param_strings
                .borrow()
                .get(&p.id)
                .cloned()
                .unwrap_or_else(|| {
                    let mut display = String::new();
                    let mut st = self.state.borrow_mut();
                    if let Some(id) = target_id
                        && let Ok(s) = st.plugin_parameter_string(id, p.id)
                    {
                        self.param_strings.borrow_mut().insert(p.id, s.clone());
                        display = s;
                    }
                    display
                });
            selected_snapshot = Some((
                p.id,
                p.title.clone(),
                display,
                p.current_normalized,
                if p.step_count > 0 {
                    1.0 / p.step_count as f64
                } else {
                    0.02
                },
                p.is_read_only(),
            ));
        }

        // プログラム一覧の現在リストをスナップショット（全件表示はしない）。
        let programs_snapshot: ProgramsSnapshot = {
            let cache = self.programs_cache.borrow();
            if cache.0 == target_id {
                if let Some(err) = &cache.2 {
                    let mut v = Vec::new();
                    v.push((0, 0, -1, String::new(), Vec::new(), Some(err.clone())));
                    if let Some((a, b, c, d, e, f)) = v.pop() {
                        Some((a, b, c, d, e, f))
                    } else {
                        None
                    }
                } else if let Some(info) = &cache.1 {
                    let lists = &info.lists;
                    if lists.is_empty() {
                        Some((0, 0, -1, String::new(), Vec::new(), None))
                    } else {
                        let idx = self.selected_list_index.get().min(lists.len() - 1);
                        self.selected_list_index.set(idx);
                        let list = &lists[idx];
                        let total_programs: usize = lists.iter().map(|l| l.programs.len()).sum();
                        Some((
                            lists.len(),
                            total_programs,
                            list.id,
                            list.name.clone(),
                            list.programs.clone(),
                            None,
                        ))
                    }
                } else {
                    None
                }
            } else {
                None
            }
        };

        // プリセット一覧（対象プラグインのものだけ表示）。
        let (presets_snapshot, presets_error) = {
            let cache = self.presets_cache.borrow();
            match &cache.1 {
                Ok(list) => {
                    let filtered: Vec<crate::preset::PluginPreset> = list
                        .iter()
                        .filter(|p| {
                            target_desc_id
                                .as_deref()
                                .map(|id| p.plugin_id == id)
                                .unwrap_or(false)
                        })
                        .cloned()
                        .collect();
                    (filtered, None)
                }
                Err(e) => (Vec::new(), Some(e.clone())),
            }
        };
        let presets_filtered_count = presets_snapshot.len();
        let shown_presets: Vec<crate::preset::PluginPreset> =
            presets_snapshot.into_iter().take(20).collect();

        let (tokens, plugins, sfz_display, saved_plugins, latency_summary, error) = {
            let guard = self.state.borrow();
            let tokens = ThemeTokens::for_theme(guard.theme());
            let mut plugins: Vec<PluginCardRow> = Vec::new();
            let mut sfz_display = "未指定（ノート再生には .sfz の設定が必要です）".to_string();
            let mut latency_summary = String::new();
            let mut error: Option<String> = None;
            if let Some(daw) = guard.daw_state() {
                for &id in daw.plugin_chain() {
                    let (name, format, path_note) = match daw.plugin_host().descriptor(id) {
                        Some(d) => {
                            let fmt = format!("{}", d.format).to_uppercase();
                            let path_note = if fmt.eq_ignore_ascii_case("VST3") {
                                d.id.clone()
                            } else {
                                String::new()
                            };
                            (d.name.clone(), fmt, path_note)
                        }
                        None => ("不明".into(), "?".into(), String::new()),
                    };
                    let latency = daw
                        .plugin_host()
                        .latency_samples(id)
                        .map(|v| format!("{v} samples"))
                        .unwrap_or_else(|e| format!("取得失敗 ({e})"));
                    let saved_bytes = daw
                        .plugin_host()
                        .last_saved_state(id)
                        .map(|s| s.len())
                        .unwrap_or(0);
                    let id_label = if path_note.is_empty() {
                        format!("{id}")
                    } else {
                        format!("{id} · {path_note}")
                    };
                    plugins.push((
                        id,
                        id_label,
                        name,
                        format,
                        latency,
                        saved_bytes,
                        guard.editor_window(id),
                    ));
                }
                match daw.latency_summary() {
                    Ok(summary) => {
                        latency_summary = format!(
                            "レイテンシ合計 {} samples / PDC {}",
                            summary.total_latency_samples,
                            summary.plugins.len()
                        );
                    }
                    Err(e) => latency_summary = format!("レイテンシ集計失敗: {e}"),
                }
                if let Some(path) = daw.sfz_path() {
                    sfz_display = path.display().to_string();
                }
                if let Some(err) = daw.last_error() {
                    error = Some(err.to_string());
                }
            } else {
                error = Some("DAW コンテナ未初期化".into());
            }
            (
                tokens,
                plugins,
                sfz_display,
                guard.daw_saved_plugin_states(),
                latency_summary,
                error,
            )
        };

        let weak = cx.weak_entity();
        let state = self.state.clone();
        let message_rc = self.message.clone();

        let command_button =
            |id: &'static str, label: &'static str, command: &'static str, active: bool| {
                let st = state.clone();
                let wk = weak.clone();
                let msg = message_rc.clone();
                compact_tool_button(
                    id,
                    label,
                    &tokens,
                    active,
                    move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                        let result = st.borrow_mut().execute_command(command);
                        *msg.borrow_mut() = match result {
                            Ok(s) => s,
                            Err(e) => format!("エラー: {e}"),
                        };
                        let _ = wk.update(cx, |_, cx| cx.notify());
                    },
                )
            };

        let vst3_load_button = {
            let input = self.vst3_path_input.clone();
            let st = state.clone();
            let wk = weak.clone();
            let msg = message_rc.clone();
            tool_button(
                "daw-load-vst3",
                "VST3を読込",
                &tokens,
                false,
                move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                    let path = input.read(cx).value().trim().to_string();
                    let result = {
                        let mut guard = st.borrow_mut();
                        guard.set_vst3_plugin_path(path);
                        guard.execute_command("daw.insert_vst3_plugin")
                    };
                    *msg.borrow_mut() = match result {
                        Ok(s) => s,
                        Err(e) => format!("エラー: {e}"),
                    };
                    let _ = wk.update(cx, |_, cx| cx.notify());
                },
            )
        };

        let pick_vst3_button = {
            let st = state.clone();
            let wk = weak.clone();
            let msg = message_rc.clone();
            let sync = self.vst3_path_sync.clone();
            compact_tool_button(
                "daw-pick-vst3",
                "参照...",
                &tokens,
                false,
                open_vst3_click!(
                    st,
                    wk,
                    msg,
                    sync,
                    self.busy.clone(),
                    "VST3 プラグインを選択"
                ),
            )
        };

        let apply_fallback_button = {
            let key_input = self.param_key_input.clone();
            let value_input = self.param_value_input.clone();
            let st = state.clone();
            let wk = weak.clone();
            let msg = message_rc.clone();
            compact_tool_button(
                "daw-apply-param",
                "適用",
                &tokens,
                false,
                move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                    let key = key_input.read(cx).value().trim().to_string();
                    let raw_value = value_input.read(cx).value().trim().to_string();
                    let result = match raw_value.parse::<f64>() {
                        Ok(value) => st.borrow_mut().set_last_plugin_parameter(&key, value),
                        Err(_) => Err(format!(
                            "パラメータ値が数値ではありません（例: 0.5）: {raw_value}"
                        )),
                    };
                    *msg.borrow_mut() = match result {
                        Ok(s) => s,
                        Err(e) => format!("エラー: {e}"),
                    };
                    let _ = wk.update(cx, |_, cx| cx.notify());
                },
            )
        };

        let preset_save_button = {
            let name_input = self.preset_name_input.clone();
            let st = state.clone();
            let wk = weak.clone();
            let msg = message_rc.clone();
            let dirty = self.presets_dirty.clone();
            compact_tool_button(
                "daw-preset-save",
                "保存",
                &tokens,
                false,
                move |_ev: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                    let name = name_input.read(cx).value().trim().to_string();
                    let result = st.borrow_mut().save_current_preset(&name);
                    *msg.borrow_mut() = match result {
                        Ok(s) => s,
                        Err(e) => format!("エラー: {e}"),
                    };
                    if !name.is_empty() {
                        name_input.update(cx, |input, cx| input.set_value("", window, cx));
                    }
                    dirty.set(true);
                    let _ = wk.update(cx, |_, cx| cx.notify());
                },
            )
        };

        // プラグインカード（VST3 エディタ開閉ボタンを含む）。
        let mut plugin_cards = div().w_full().flex().flex_col().gap(px(tokens.spacing_xs));
        if plugins.is_empty() {
            plugin_cards = plugin_cards.child(
                div()
                    .font(ui_font())
                    .text_size(px(tokens.font_size_sm))
                    .text_color(rgb(tokens.text_muted))
                    .child("まだプラグインはありません。VST3 を読み込むか、参照 CLAP を挿入してください。"),
            );
        }
        for (idx, (host_id, id_label, name, format, latency, saved_bytes, editor_window)) in
            plugins.iter().enumerate()
        {
            let is_vst3 = format.eq_ignore_ascii_case("VST3");
            let editor_label = if editor_window.is_some() {
                "エディタを閉じる"
            } else {
                "エディタを開く"
            };
            let editor_button = if is_vst3 {
                let st = state.clone();
                let wk = weak.clone();
                let msg = message_rc.clone();
                let host_id = *host_id;
                let open_now = editor_window.is_some();
                compact_tool_button_dyn(
                    ("daw-editor-toggle", idx),
                    editor_label,
                    &tokens,
                    open_now,
                    move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                        let result = {
                            let mut guard = st.borrow_mut();
                            if open_now {
                                guard
                                    .close_plugin_editor(host_id)
                                    .map(|()| "エディタを閉じました".to_string())
                            } else {
                                guard.open_plugin_editor(host_id).map(|window| {
                                    format!("エディタを開きました: window=0x{window:x}")
                                })
                            }
                        };
                        *msg.borrow_mut() = match result {
                            Ok(s) => s,
                            Err(e) => format!("エラー: {e}"),
                        };
                        let _ = wk.update(cx, |_, cx| cx.notify());
                    },
                )
                .into_any_element()
            } else {
                div()
                    .font(ui_font())
                    .text_size(px(tokens.font_size_sm))
                    .text_color(rgb(tokens.text_muted))
                    .child("参照 CLAP")
                    .into_any_element()
            };
            plugin_cards = plugin_cards.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .px(px(10.0))
                    .py(px(tokens.spacing_sm))
                    .rounded(px(tokens.radius_panel))
                    .bg(rgb(tokens.surface_alt))
                    .border_1()
                    .border_color(rgb(if is_vst3 {
                        mix_color(tokens.accent, tokens.border, 0.45)
                    } else {
                        tokens.border
                    }))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(tokens.spacing_xs))
                            .child(
                                div()
                                    .flex_none()
                                    .h(px(18.0))
                                    .px(px(tokens.spacing_xs))
                                    .flex()
                                    .items_center()
                                    .rounded(px(tokens.radius))
                                    .bg(rgb(if is_vst3 {
                                        tokens.accent_soft
                                    } else {
                                        tokens.surface
                                    }))
                                    .border_1()
                                    .border_color(rgb(if is_vst3 {
                                        tokens.accent
                                    } else {
                                        tokens.border
                                    }))
                                    .font(ui_font_weight(600.0))
                                    .text_size(px(tokens.font_size_sm))
                                    .text_color(rgb(if is_vst3 {
                                        tokens.accent
                                    } else {
                                        tokens.text_muted
                                    }))
                                    .child(format.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .font(ui_font_weight(600.0))
                                    .text_size(px(tokens.font_size_sm))
                                    .text_color(rgb(tokens.text))
                                    .child(name.clone()),
                            )
                            .child(editor_button),
                    )
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .font(mono_font())
                            .text_size(px(tokens.font_size_sm))
                            .text_color(rgb(tokens.text_muted))
                            .child(id_label.clone()),
                    )
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .font(mono_font())
                            .text_size(px(tokens.font_size_sm))
                            .text_color(rgb(tokens.text_muted))
                            .when_some(*editor_window, |this, window_id| {
                                this.child(format!(
                                    "レイテンシ {latency} · 保存 {saved_bytes} B · editor 0x{window_id:x}"
                                ))
                            })
                            .when(editor_window.is_none(), |this| {
                                this.child(format!(
                                    "レイテンシ {latency} · 保存 {saved_bytes} B"
                                ))
                            }),
                    ),
            );
        }

        let load_card = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(tokens.spacing_sm))
            .p(px(10.0))
            .rounded(px(tokens.radius_panel))
            .bg(rgb(tokens.surface_alt))
            .border_1()
            .border_color(rgb(tokens.border))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .pr(px(tokens.spacing_sm))
                    .child(
                        text_label("VST3 プラグイン", &tokens, TextKind::Body).into_any_element(),
                    )
                    .child(
                        div()
                            .font(ui_font())
                            .text_size(px(tokens.font_size_sm))
                            .text_color(rgb(tokens.text_muted))
                            .truncate()
                            .child("VST3/.so"),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(tokens.spacing_xs))
                    .child(Input::new(&self.vst3_path_input).w(px(176.0)))
                    .child(pick_vst3_button),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(tokens.spacing_xs))
                    .child(vst3_load_button)
                    .child(command_button(
                        "daw-insert-plugin",
                        "CLAP挿入",
                        "daw.insert_plugin",
                        false,
                    )),
            );

        // パラメータセクション（フィルタ＋遅延表示＋選択編集＋特殊パラメータ）。
        let mut param_rows = div()
            .id("daw-param-list-scroll")
            .w_full()
            .max_h(px(208.0))
            .scrollbar_width(px(8.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.0));
        for p in &visible_params {
            let selected = selected_param_id == Some(p.id);
            let mut flags = Vec::new();
            if p.is_program_change() {
                flags.push("PGM");
            }
            if p.is_bypass() {
                flags.push("BYP");
            }
            if p.is_list() {
                flags.push("LIST");
            }
            if p.is_read_only() {
                flags.push("RO");
            }
            if p.can_automate() {
                flags.push("AUTO");
            }
            let flags_text = flags.join("/");
            let display = self
                .param_strings
                .borrow()
                .get(&p.id)
                .cloned()
                .unwrap_or_default();
            let title_short: String = parameter_title_for_display(&p.title).to_string();
            let param_cell = self.selected_param.clone();
            let norm_input = self.param_norm_input.clone();
            let wk = weak.clone();
            let pid = p.id;
            let current = p.current_normalized;
            param_rows = param_rows.child(
                div()
                    .id(("daw-param-row", p.id as usize))
                    .cursor_pointer()
                    .focusable()
                    .w_full()
                    .flex_none()
                    .min_h(px(42.0))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .px(px(tokens.spacing_sm))
                    .py(px(4.0))
                    .rounded(px(tokens.radius))
                    .bg(rgb(if selected {
                        tokens.accent_soft
                    } else {
                        tokens.surface
                    }))
                    .border_1()
                    .border_color(rgb(if selected {
                        tokens.accent
                    } else {
                        tokens.border
                    }))
                    .on_click(
                        move |_ev: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                            param_cell.set(Some(pid));
                            let value_text = format!("{current:.3}");
                            norm_input.update(cx, |input, cx| {
                                input.set_value(value_text.clone(), window, cx);
                            });
                            let _ = wk.update(cx, |_, cx| cx.notify());
                        },
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(tokens.spacing_xs))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .font(ui_font_weight(if selected { 600.0 } else { 500.0 }))
                                    .text_size(px(tokens.font_size_sm))
                                    .text_color(rgb(tokens.text))
                                    .truncate()
                                    .child(format!("{} · {}", p.id, title_short)),
                            )
                            .when(!flags_text.is_empty(), |this| {
                                this.child(
                                    div()
                                        .flex_none()
                                        .font(mono_font())
                                        .text_size(px(tokens.font_size_sm))
                                        .text_color(rgb(tokens.text_muted))
                                        .child(flags_text),
                                )
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(tokens.spacing_sm))
                            .font(mono_font())
                            .text_size(px(tokens.font_size_sm))
                            .text_color(rgb(tokens.text_muted))
                            .child(format!("{:.3}", p.current_normalized))
                            .when(!display.is_empty(), |this| {
                                this.child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .truncate()
                                        .child(display.clone()),
                                )
                            }),
                    ),
            );
        }
        let param_count_label = if params_total > 0 {
            format!(
                "表示 {} / 絞込 {} / 全 {}",
                visible_params.len(),
                params_filtered,
                params_total
            )
        } else {
            "パラメータなし（VST3 を読み込むと一覧を取得します）".to_string()
        };
        let param_header_card = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(tokens.spacing_xs))
            .p(px(10.0))
            .rounded(px(tokens.radius_panel))
            .bg(rgb(tokens.surface_alt))
            .border_1()
            .border_color(rgb(tokens.border))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .pr(px(tokens.spacing_sm))
                    .child(text_label("パラメータ", &tokens, TextKind::Body).into_any_element())
                    .child(
                        div()
                            .font(mono_font())
                            .text_size(px(tokens.font_size_sm))
                            .text_color(rgb(tokens.text_muted))
                            .child(format!("{} 件", params_total)),
                    ),
            )
            .child(Input::new(&self.param_filter_input).w(px(232.0)))
            .child(
                div()
                    .font(mono_font())
                    .text_size(px(tokens.font_size_sm))
                    .text_color(rgb(tokens.text_muted))
                    .child(param_count_label),
            )
            .when_some(params_error.clone(), |this, e| {
                this.child(error_card("パラメータ取得", e, &tokens, None))
            });
        let mut param_list_card = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(tokens.spacing_xs))
            .p(px(10.0))
            .rounded(px(tokens.radius_panel))
            .bg(rgb(tokens.surface_alt))
            .border_1()
            .border_color(rgb(tokens.border))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .pr(px(tokens.spacing_sm))
                    .child(text_label("パラメータ一覧", &tokens, TextKind::Body).into_any_element())
                    .child(
                        div()
                            .font(mono_font())
                            .text_size(px(tokens.font_size_sm))
                            .text_color(rgb(tokens.text_muted))
                            .child(format!("{} / {}", visible_params.len(), params_total)),
                    ),
            );
        if !special_params.is_empty() {
            let mut special_row = div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(tokens.spacing_xs))
                .child(text_label("特殊", &tokens, TextKind::Muted));
            for (pid, title, current) in &special_params {
                let pid = *pid;
                let current = *current;
                let st = state.clone();
                let wk = weak.clone();
                let msg = message_rc.clone();
                let reload = self.reload_params.clone();
                let title_c = title.clone();
                let next = if current >= 0.5 { 0.0 } else { 1.0 };
                special_row = special_row.child(compact_tool_button_dyn(
                    ("daw-special-param", pid as usize),
                    format!("{title_c} ({current:.2})"),
                    &tokens,
                    current >= 0.5,
                    move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                        let result = match target_id {
                            Some(id) => st.borrow_mut().set_plugin_parameter_by_id(id, pid, next),
                            None => Err("対象プラグインがありません".into()),
                        };
                        *msg.borrow_mut() = match result {
                            Ok(s) => s,
                            Err(e) => format!("エラー: {e}"),
                        };
                        reload.set(true);
                        let _ = wk.update(cx, |_, cx| cx.notify());
                    },
                ));
            }
            param_list_card = param_list_card.child(special_row);
        }
        if !visible_params.is_empty() {
            param_list_card = param_list_card.child(param_rows);
        }
        if let Some((pid, title, display, current, step, read_only)) = selected_snapshot {
            let title_short: String = parameter_title_for_display(&title).to_string();
            let selected_controls = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(tokens.spacing_xs))
                .p(px(tokens.spacing_sm))
                .rounded(px(tokens.radius))
                .bg(rgb(tokens.surface))
                .border_1()
                .border_color(rgb(tokens.accent))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(tokens.spacing_xs))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .font(ui_font_weight(600.0))
                                .text_size(px(tokens.font_size_sm))
                                .text_color(rgb(tokens.text))
                                .truncate()
                                .child(format!("{} · {}", pid, title_short)),
                        )
                        .when(read_only, |this| {
                            this.child(text_label("RO", &tokens, TextKind::Muted))
                        }),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(tokens.spacing_xs))
                        .font(mono_font())
                        .text_size(px(tokens.font_size_sm))
                        .text_color(rgb(tokens.text_muted))
                        .child(format!("現在 {current:.3}"))
                        .when(!display.is_empty(), |this| this.child(display.clone())),
                );
            let prev_val = (current - step).clamp(0.0, 1.0);
            let next_val = (current + step).clamp(0.0, 1.0);
            let make_apply = |value: f64| {
                let st = state.clone();
                let wk = weak.clone();
                let msg = message_rc.clone();
                let reload = self.reload_params.clone();
                let norm_input = self.param_norm_input.clone();
                move |_ev: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                    let result = match target_id {
                        Some(id) => st.borrow_mut().set_plugin_parameter_by_id(id, pid, value),
                        None => Err("対象プラグインがありません".into()),
                    };
                    *msg.borrow_mut() = match result {
                        Ok(s) => s,
                        Err(e) => format!("エラー: {e}"),
                    };
                    norm_input.update(cx, |input, cx| {
                        input.set_value(format!("{value:.3}"), window, cx);
                    });
                    reload.set(true);
                    let _ = wk.update(cx, |_, cx| cx.notify());
                }
            };
            let dec_handler = make_apply(prev_val);
            let inc_handler = make_apply(next_val);
            let numeric_apply = {
                let st = state.clone();
                let wk = weak.clone();
                let msg = message_rc.clone();
                let reload = self.reload_params.clone();
                let norm_input = self.param_norm_input.clone();
                move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                    let raw = norm_input.read(cx).value().trim().to_string();
                    let result = match raw.parse::<f64>() {
                        Ok(v) if (0.0..=1.0).contains(&v) => match target_id {
                            Some(id) => st.borrow_mut().set_plugin_parameter_by_id(id, pid, v),
                            None => Err("対象プラグインがありません".into()),
                        },
                        Ok(_) => Err("パラメータ値は 0.0〜1.0 の範囲で指定してください".into()),
                        Err(_) => Err(format!("パラメータ値が数値ではありません: {raw}")),
                    };
                    *msg.borrow_mut() = match result {
                        Ok(s) => s,
                        Err(e) => format!("エラー: {e}"),
                    };
                    reload.set(true);
                    let _ = wk.update(cx, |_, cx| cx.notify());
                }
            };
            param_list_card = param_list_card.child(
                selected_controls
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(tokens.spacing_xs))
                            .child(compact_tool_button(
                                "daw-param-dec",
                                "−",
                                &tokens,
                                false,
                                dec_handler,
                            ))
                            .child(compact_tool_button(
                                "daw-param-inc",
                                "＋",
                                &tokens,
                                false,
                                inc_handler,
                            ))
                            .child(Input::new(&self.param_norm_input).w(px(84.0)))
                            .child(compact_tool_button(
                                "daw-param-apply-selected",
                                "適用",
                                &tokens,
                                false,
                                numeric_apply,
                            )),
                    )
                    .child(
                        div()
                            .font(ui_font())
                            .text_size(px(tokens.font_size_sm))
                            .text_color(rgb(tokens.text_muted))
                            .child("−/＋ は 1 ステップ（連続値は 0.02）、数値は 0.0〜1.0。変更は次回の状態保存/プリセット/プロジェクト保存に反映されます。"),
                    ),
            );
        }

        // プログラム / ユニット管理。
        let program_header_meta = programs_snapshot
            .as_ref()
            .map(|(lists, programs, _, _, _, err)| {
                if err.is_some() {
                    "取得エラー".to_string()
                } else if *lists == 0 {
                    "非対応".to_string()
                } else {
                    format!("{}L / {}P", lists, programs)
                }
            })
            .unwrap_or_else(|| "未取得".to_string());
        let mut program_card = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(8.0))
            .rounded(px(tokens.radius_panel))
            .bg(rgb(tokens.surface_alt))
            .border_1()
            .border_color(rgb(tokens.border))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .pr(px(tokens.spacing_sm))
                    .child(
                        div()
                            .flex_none()
                            .truncate()
                            .font(ui_font_weight(600.0))
                            .text_size(px(tokens.font_size))
                            .text_color(rgb(tokens.text))
                            .child("プログラム"),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font(mono_font())
                            .text_size(px(tokens.font_size_sm))
                            .text_color(rgb(tokens.text_muted))
                            .child(program_header_meta.clone()),
                    ),
            );
        if let Some((list_count, _total_programs, list_id, list_name, programs, prog_err)) =
            programs_snapshot
        {
            if let Some(err) = prog_err {
                program_card = program_card.child(error_card("プログラム一覧", err, &tokens, None));
            } else if list_count == 0 {
                program_card = program_card.child(
                    div()
                        .font(ui_font())
                        .text_size(px(tokens.font_size_sm))
                        .text_color(rgb(tokens.text_muted))
                        .child("このプラグインはプログラムリストデータ未対応です（program list なし）。"),
                );
            } else {
                let idx = self.selected_list_index.get();
                let prev_list = {
                    let cell = self.selected_list_index.clone();
                    let wk = weak.clone();
                    move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                        cell.set(if idx == 0 { list_count - 1 } else { idx - 1 });
                        let _ = wk.update(cx, |_, cx| cx.notify());
                    }
                };
                let next_list = {
                    let cell = self.selected_list_index.clone();
                    let wk = weak.clone();
                    move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                        cell.set((idx + 1) % list_count);
                        let _ = wk.update(cx, |_, cx| cx.notify());
                    }
                };
                let current_index_input =
                    self.program_index_input.read(cx).value().trim().to_string();
                let current_index = current_index_input.parse::<i32>().unwrap_or(0);
                let preview_name = programs
                    .iter()
                    .find(|p| p.index == current_index)
                    .map(|p| p.name.clone());
                let preview_text = match preview_name {
                    Some(n) => format!("{n} (idx {current_index})"),
                    None => format!("範囲外 (idx {current_index})"),
                };
                let load_program = {
                    let input = self.program_index_input.clone();
                    let st = state.clone();
                    let wk = weak.clone();
                    let msg = message_rc.clone();
                    let reload = self.reload_params.clone();
                    move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                        let raw = input.read(cx).value().trim().to_string();
                        let result = match raw.parse::<i32>() {
                            Ok(index) => match target_id {
                                Some(id) => {
                                    st.borrow_mut().select_plugin_program(id, list_id, index)
                                }
                                None => Err("対象プラグインがありません".into()),
                            },
                            Err(_) => Err(format!("プログラム番号が数値ではありません: {raw}")),
                        };
                        *msg.borrow_mut() = match result {
                            Ok(s) => s,
                            Err(e) => format!("エラー: {e}"),
                        };
                        reload.set(true);
                        let _ = wk.update(cx, |_, cx| cx.notify());
                    }
                };
                program_card = program_card
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(tokens.spacing_xs))
                            .child(compact_tool_button(
                                "daw-program-prev-list",
                                "前",
                                &tokens,
                                false,
                                prev_list,
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .font(ui_font_weight(500.0))
                                    .text_size(px(tokens.font_size_sm))
                                    .text_color(rgb(tokens.text))
                                    .child(format!("{}/{}: {}", idx + 1, list_count, list_name)),
                            )
                            .child(compact_tool_button(
                                "daw-program-next-list",
                                "次",
                                &tokens,
                                false,
                                next_list,
                            )),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(tokens.spacing_xs))
                            .child(Input::new(&self.program_index_input).w(px(76.0)))
                            .child(compact_tool_button(
                                "daw-program-load",
                                "読込",
                                &tokens,
                                false,
                                load_program,
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .font(mono_font())
                                    .text_size(px(tokens.font_size_sm))
                                    .text_color(rgb(tokens.text_muted))
                                    .child(preview_text),
                            ),
                    );
            }
        } else {
            program_card = program_card.child(
                div()
                    .font(ui_font())
                    .text_size(px(tokens.font_size_sm))
                    .text_color(rgb(tokens.text_muted))
                    .child("プラグインを読み込むとプログラム情報を取得します。"),
            );
        }

        // ユーザープリセット管理。
        let mut preset_card = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(8.0))
            .rounded(px(tokens.radius_panel))
            .bg(rgb(tokens.surface_alt))
            .border_1()
            .border_color(rgb(tokens.border))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .pr(px(tokens.spacing_sm))
                    .child(text_label("プリセット", &tokens, TextKind::Body).into_any_element())
                    .child(
                        div()
                            .font(mono_font())
                            .text_size(px(tokens.font_size_sm))
                            .text_color(rgb(tokens.text_muted))
                            .child(format!("{} 件", presets_filtered_count)),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(tokens.spacing_xs))
                    .child(Input::new(&self.preset_name_input).w(px(142.0)))
                    .child(preset_save_button),
            );
        if let Some(err) = presets_error {
            preset_card = preset_card.child(error_card("プリセット", err, &tokens, None));
        }
        let mut preset_rows = div()
            .id("daw-preset-list-scroll")
            .w_full()
            .max_h(px(132.0))
            .scrollbar_width(px(8.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(tokens.spacing_xs));
        for (idx, preset) in shown_presets.iter().enumerate() {
            let name = preset.name.clone();
            let created = preset.created_at.clone();
            let name_load = name.clone();
            let st = state.clone();
            let wk = weak.clone();
            let msg = message_rc.clone();
            let reload = self.reload_params.clone();
            let load_btn = compact_tool_button_dyn(
                ("daw-preset-load", idx),
                "読込",
                &tokens,
                false,
                move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                    let result = st.borrow_mut().load_plugin_preset(&name_load);
                    *msg.borrow_mut() = match result {
                        Ok(s) => s,
                        Err(e) => format!("エラー: {e}"),
                    };
                    reload.set(true);
                    let _ = wk.update(cx, |_, cx| cx.notify());
                },
            );
            let name_del = name.clone();
            let st = state.clone();
            let wk = weak.clone();
            let msg = message_rc.clone();
            let dirty = self.presets_dirty.clone();
            let reload = self.reload_params.clone();
            let del_btn = compact_tool_button_dyn(
                ("daw-preset-delete", idx),
                "削除",
                &tokens,
                false,
                move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                    let result = st.borrow_mut().delete_plugin_preset(&name_del);
                    *msg.borrow_mut() = match result {
                        Ok(s) => s,
                        Err(e) => format!("エラー: {e}"),
                    };
                    dirty.set(true);
                    reload.set(true);
                    let _ = wk.update(cx, |_, cx| cx.notify());
                },
            );
            preset_rows = preset_rows.child(
                div()
                    .w_full()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .px(px(tokens.spacing_sm))
                    .py(px(tokens.spacing_xs))
                    .rounded(px(tokens.radius))
                    .bg(rgb(tokens.surface))
                    .border_1()
                    .border_color(rgb(tokens.border))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(tokens.spacing_xs))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .font(ui_font_weight(600.0))
                                    .text_size(px(tokens.font_size_sm))
                                    .text_color(rgb(tokens.text))
                                    .child(name.clone()),
                            )
                            .child(load_btn)
                            .child(del_btn),
                    )
                    .child(
                        div()
                            .w_full()
                            .font(mono_font())
                            .text_size(px(tokens.font_size_sm))
                            .text_color(rgb(tokens.text_muted))
                            .child(created.clone()),
                    ),
            );
        }
        preset_card = preset_card.child(preset_rows);

        // 状態保存・復旧・削除・手動 key/value・SFZ。
        let controls_card = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(tokens.spacing_xs))
            .p(px(tokens.spacing_sm))
            .rounded(px(tokens.radius_panel))
            .bg(rgb(tokens.surface_alt))
            .border_1()
            .border_color(rgb(tokens.border))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        text_label("状態 / フォールバック設定", &tokens, TextKind::Body)
                            .into_any_element(),
                    )
                    .child(
                        div()
                            .font(mono_font())
                            .text_size(px(tokens.font_size_sm))
                            .text_color(rgb(tokens.text_muted))
                            .child(format!("保存 {saved_plugins} 件")),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(tokens.spacing_xs))
                    .child(command_button(
                        "daw-save-plugin-state",
                        "状態保存",
                        "daw.save_plugin_state",
                        false,
                    ))
                    .child(command_button(
                        "daw-recover-plugin",
                        "復旧",
                        "daw.recover_plugin",
                        false,
                    ))
                    .child(command_button(
                        "daw-remove-plugin",
                        "最後を削除",
                        "daw.remove_plugin",
                        false,
                    )),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(tokens.spacing_xs))
                    .child(Input::new(&self.param_key_input).w(px(64.0)))
                    .child(Input::new(&self.param_value_input).w(px(88.0)))
                    .child(apply_fallback_button),
            )
            .child(
                div()
                    .font(ui_font())
                    .text_size(px(tokens.font_size_sm))
                    .text_color(rgb(tokens.text_muted))
                    .child("手動 key/value フォールバック（例: key=0, value=0.5）"),
            );

        let sfz_card = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(tokens.spacing_xs))
            .p(px(8.0))
            .rounded(px(tokens.radius_panel))
            .bg(rgb(tokens.surface))
            .border_1()
            .border_color(rgb(tokens.border))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(tokens.spacing_xs))
                    .child(text_label("SFZ 音源", &tokens, TextKind::Muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .font(mono_font())
                            .text_size(px(tokens.font_size_sm))
                            .text_color(rgb(tokens.text_muted))
                            .child(sfz_display.clone()),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(tokens.spacing_xs))
                    .child(compact_tool_button(
                        "daw-open-sfz",
                        "SFZを開く",
                        &tokens,
                        false,
                        open_file_click!(
                            state,
                            weak,
                            self.message.clone(),
                            "SFZ 音源を開く",
                            |s: &mut ShellState, p: &std::path::Path| s.set_daw_sfz_file(p)
                        ),
                    ))
                    .child(command_button(
                        "daw-clear-sfz",
                        "SFZ解除",
                        "daw.clear_sfz",
                        false,
                    )),
            );

        let message = self.message.borrow().clone();
        let busy_fraction = busy_progress_fraction(self.busy.get());
        let is_error_message = message.starts_with("エラー")
            || message.contains("失敗")
            || message.contains("できません")
            || message.contains("見つかりません")
            || message.contains("破損");
        let content = div()
            .w_full()
            .px(px(tokens.spacing_md))
            .py(px(tokens.spacing_sm))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .when_some(busy_fraction, |this, fraction| {
                this.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(tokens.spacing_xs))
                        .p(px(10.0))
                        .rounded(px(tokens.radius_panel))
                        .bg(rgb(tokens.surface_alt))
                        .border_1()
                        .border_color(rgb(tokens.border))
                        .child(
                            div()
                                .font(ui_font_weight(500.0))
                                .text_size(px(tokens.font_size_sm))
                                .text_color(rgb(tokens.text))
                                .child("VST3 を選択中 / ファイル処理を待機しています…"),
                        )
                        .child(progress_bar(fraction, &tokens)),
                )
            })
            .when_some(error, |this, err| {
                this.child(error_card("プラグイン状態", err, &tokens, None))
            })
            .when(is_error_message, |this| {
                this.child(error_card("プラグイン操作", message.clone(), &tokens, None))
            })
            .when(!message.is_empty() && !is_error_message, |this| {
                this.child(text_label(message.clone(), &tokens, TextKind::Muted))
            })
            .child(load_card)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(tokens.spacing_xs))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                text_label("プラグインチェーン", &tokens, TextKind::Body)
                                    .into_any_element(),
                            )
                            .child(
                                div()
                                    .font(mono_font())
                                    .text_size(px(tokens.font_size_sm))
                                    .text_color(rgb(tokens.text_muted))
                                    .child(format!("{} 件", plugins.len())),
                            ),
                    )
                    .child(plugin_cards)
                    .when(!latency_summary.is_empty(), |this| {
                        this.child(
                            div()
                                .font(mono_font())
                                .text_size(px(tokens.font_size_sm))
                                .text_color(rgb(tokens.text_muted))
                                .child(latency_summary.clone()),
                        )
                    }),
            )
            .child(param_header_card)
            .child(program_card)
            .child(preset_card)
            .child(param_list_card)
            .child(controls_card)
            .child(sfz_card);
        div()
            .id("daw-plugin-rack-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(tokens.surface))
            .font(ui_font())
            .text_color(rgb(tokens.text))
            .child(
                div()
                    .id("daw-plugin-rack-scroll")
                    .w_full()
                    .flex_1()
                    .min_h(px(0.0))
                    .scrollbar_width(px(8.0))
                    .overflow_y_scroll()
                    .child(
                        content.with_animation(
                            ("daw-plugin-content", target_id.is_some() as usize),
                            Animation::new(tokens.motion.duration_large)
                                .with_easing(|t| 1.0 - (1.0 - t).powi(2)),
                            |el, t| el.opacity(t),
                        ),
                    ),
            )
    }
}

/// ビット低減 FX パネル（Bottom）。
pub struct DawBitReductionPanel {
    state: SharedState,
    focus_handle: FocusHandle,
}

impl DawBitReductionPanel {
    fn new(state: SharedState, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            state,
            focus_handle: cx.focus_handle(),
        }
    }
}

impl EventEmitter<PanelEvent> for DawBitReductionPanel {}

impl Focusable for DawBitReductionPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for DawBitReductionPanel {
    fn panel_name(&self) -> &'static str {
        "DawBitReductionPanel"
    }
}

impl Panel for DawBitReductionPanel {
    fn tab_name(&self, _cx: &App) -> Option<gpui::SharedString> {
        Some("ビット低減".into())
    }
    fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        "ビット低減"
    }
}

impl Render for DawBitReductionPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (tokens, params, source_rate, error) = {
            let guard = self.state.borrow();
            let tokens = ThemeTokens::for_theme(guard.theme());
            let daw = guard.daw_state();
            let params = daw.and_then(|d| d.bit_reduction());
            let source_rate = daw.map(|d| d.sample_rate()).unwrap_or(48_000);
            let error = daw.and_then(|d| d.last_error().map(str::to_string));
            (tokens, params, source_rate, error)
        };
        let enabled = params.is_some();
        let weak = cx.weak_entity();
        let state = self.state.clone();
        let status_color = if enabled {
            tokens.success
        } else {
            tokens.text_muted
        };
        let mut body = div()
            .w_full()
            .px(px(tokens.spacing_md))
            .py(px(tokens.spacing_sm))
            .flex()
            .flex_col()
            .gap(px(tokens.spacing_sm))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(tokens.spacing_sm))
                    .child(
                        div()
                            .h(px(24.0))
                            .px(px(tokens.spacing_sm))
                            .flex()
                            .items_center()
                            .gap(px(tokens.space_2))
                            .rounded(px(tokens.radius))
                            .bg(rgb(if enabled {
                                mix_color(tokens.success, tokens.surface, 0.12)
                            } else {
                                tokens.surface
                            }))
                            .border_1()
                            .border_color(rgb(if enabled {
                                tokens.success
                            } else {
                                tokens.border
                            }))
                            .child(
                                div()
                                    .size(px(6.0))
                                    .rounded(px(tokens.radius_pill))
                                    .bg(rgb(status_color)),
                            )
                            .child(
                                div()
                                    .font(ui_font_weight(600.0))
                                    .text_size(px(tokens.font_size_sm))
                                    .text_color(rgb(status_color))
                                    .child(if enabled { "状態: ON" } else { "状態: OFF" }),
                            ),
                    )
                    .child(compact_tool_button(
                        "daw-toggle-bit-reduction",
                        if enabled {
                            "ビット低減をOFFにする"
                        } else {
                            "ビット低減をONにする"
                        },
                        &tokens,
                        false,
                        command_click!(state, weak, "daw.toggle_bit_reduction"),
                    )),
            );
        if let Some(p) = params {
            body = body.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(tokens.spacing_xs))
                    .p(px(tokens.spacing_md))
                    .rounded(px(tokens.radius_panel))
                    .bg(rgb(tokens.surface))
                    .border_1()
                    .border_color(rgb(tokens.border))
                    .child(
                        div()
                            .font(mono_font())
                            .text_size(px(tokens.font_size))
                            .text_color(rgb(tokens.text))
                            .child(format!("{} bit / {} Hz", p.bit_depth, p.target_sample_rate)),
                    )
                    .child(text_label(
                        format!(
                            "入力 {} Hz → 出力 {} Hz（1/{:.0} 相当）",
                            source_rate,
                            p.target_sample_rate,
                            source_rate as f64 / p.target_sample_rate.max(1) as f64
                        ),
                        &tokens,
                        TextKind::Muted,
                    )),
            );
        }
        body = body.child(text_label(
            "ビット深度量子化＋サンプル＆ホールドによるサンプルレート低減。",
            &tokens,
            TextKind::Muted,
        ));
        if let Some(err) = error {
            body = body.child(error_card("ビット低減", err, &tokens, None));
        }
        div()
            .id("daw-bit-reduction-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(tokens.background))
            .font(ui_font())
            .text_color(rgb(tokens.text))
            .child(body)
    }
}

/// 画面鍵盤パネル（Bottom、DAW/Retro 共通）。
///
/// 鍵を押すとライブ試聴シンセで即時発音する（SFZ の完全リアルタイム化は T19）。
/// 押下状態の真実は `ShellState::keyboard`、発音経路はロックフリー制御キュー。
pub struct ScreenKeyboardPanel {
    state: SharedState,
    focus_handle: FocusHandle,
}

impl ScreenKeyboardPanel {
    fn new(state: SharedState, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            state,
            focus_handle: cx.focus_handle(),
        }
    }
}

impl EventEmitter<PanelEvent> for ScreenKeyboardPanel {}

impl Focusable for ScreenKeyboardPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for ScreenKeyboardPanel {
    fn panel_name(&self) -> &'static str {
        "ScreenKeyboardPanel"
    }
}

impl Panel for ScreenKeyboardPanel {
    fn tab_name(&self, _cx: &App) -> Option<gpui::SharedString> {
        Some("画面鍵盤".into())
    }
    fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        "画面鍵盤"
    }
}

impl Render for ScreenKeyboardPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let area_w = (window.viewport_size().width / px(1.0) - 40.0).max(300.0);
        // DockArea のタブバーぶんを差し引いた実効高。104px は 164px パネル前提の値で、
        // 実アプリではステータス行と重ならないよう 80px に収める（トークンは予約値）。
        let keys_h = (dimensions::BOTTOM_TRAY_HEIGHT
            - dimensions::PANEL_HEADER_COMPACT_HEIGHT
            - dimensions::TOOLBAR_BUTTON_HEIGHT
            - 16.0)
            .max(64.0);
        let (tokens, pressed, midi_status, rects) = {
            let guard = self.state.borrow();
            let kb = guard.keyboard();
            (
                ThemeTokens::for_theme(guard.theme()),
                kb.pressed().to_vec(),
                guard.midi_input_status().to_string(),
                crate::keyboard::layout_keyboard(kb, area_w as f64, keys_h as f64),
            )
        };
        let weak = cx.weak_entity();
        let name = |n: u8| crate::keyboard::note_name(n);
        let mut whites: Vec<(u8, crate::keyboard::KeyRect)> = Vec::new();
        let mut blacks: Vec<(u8, crate::keyboard::KeyRect)> = Vec::new();
        for rect in rects {
            if rect.black {
                blacks.push((rect.note, rect));
            } else {
                whites.push((rect.note, rect));
            }
        }
        let mut key_layer = div().relative().w_full().h(px(keys_h));
        for (note, rect) in whites {
            let is_pressed = pressed.contains(&note);
            let (bg, _fg, border) = key_colors(&tokens, false, is_pressed);
            let c4 = note == 60;
            // A Quiet Console: 鍵盤ラベルは C3 / C4 / C5 のみ。押下 C4 は accent。
            let show_label = matches!(note, 48 | 60 | 72);
            let label_color = if is_pressed {
                tokens.on_accent
            } else {
                tokens.key_black
            };
            let press_state = self.state.clone();
            let press_weak = weak.clone();
            let release_state = self.state.clone();
            let release_weak = weak.clone();
            let release_out_state = self.state.clone();
            let release_out_weak = weak.clone();
            let focus = tokens.focus;
            let key_div = div()
                .id(("screen-key", note as usize))
                .aria_label(name(note))
                .aria_selected(is_pressed)
                .absolute()
                .left(px(rect.x as f32))
                .top(px(rect.y as f32))
                .w(px(rect.width as f32))
                .h(px(rect.height as f32))
                .rounded(px(tokens.radius))
                .bg(rgb(bg))
                .border_1()
                .border_color(rgb(border))
                .flex()
                .flex_col()
                .items_center()
                .justify_end()
                .pb(px(tokens.spacing_xs))
                .cursor_pointer()
                .focusable()
                .focus_visible(move |style| style.border_2().border_color(rgb(focus)))
                .font(ui_font())
                .font_weight(gpui::FontWeight(if c4 { 600.0 } else { 500.0 }))
                .text_size(px(tokens.font_size_sm))
                .line_height(relative(1.0))
                .text_color(rgb(label_color))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    move |_event: &gpui::MouseDownEvent, _window: &mut Window, cx: &mut App| {
                        let _ = press_state.borrow_mut().keyboard_press(note, 100);
                        let _ = press_weak.update(cx, |_, cx| cx.notify());
                    },
                )
                .on_mouse_up(
                    gpui::MouseButton::Left,
                    move |_event: &gpui::MouseUpEvent, _window: &mut Window, cx: &mut App| {
                        let _ = release_state.borrow_mut().keyboard_release(note);
                        let _ = release_weak.update(cx, |_, cx| cx.notify());
                    },
                )
                .on_mouse_up_out(
                    gpui::MouseButton::Left,
                    move |_event: &gpui::MouseUpEvent, _window: &mut Window, cx: &mut App| {
                        let _ = release_out_state.borrow_mut().keyboard_release(note);
                        let _ = release_out_weak.update(cx, |_, cx| cx.notify());
                    },
                )
                .when(show_label, |this| this.child(name(note)));
            key_layer = key_layer.child(key_div);
        }
        for (note, rect) in blacks {
            let is_pressed = pressed.contains(&note);
            let (bg, _fg, border) = key_colors(&tokens, true, is_pressed);
            let press_state = self.state.clone();
            let press_weak = weak.clone();
            let release_state = self.state.clone();
            let release_weak = weak.clone();
            let release_out_state = self.state.clone();
            let release_out_weak = weak.clone();
            let focus = tokens.focus;
            let key_div = div()
                .id(("screen-key", note as usize))
                .aria_label(name(note))
                .aria_selected(is_pressed)
                .absolute()
                .left(px(rect.x as f32))
                .top(px(rect.y as f32))
                .w(px(rect.width as f32))
                .h(px(rect.height as f32))
                .rounded_b(px(tokens.radius))
                .bg(rgb(bg))
                .border_1()
                .border_color(rgb(border))
                .cursor_pointer()
                .focusable()
                .focus_visible(move |style| style.border_2().border_color(rgb(focus)))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    move |_event: &gpui::MouseDownEvent, _window: &mut Window, cx: &mut App| {
                        let _ = press_state.borrow_mut().keyboard_press(note, 100);
                        let _ = press_weak.update(cx, |_, cx| cx.notify());
                    },
                )
                .on_mouse_up(
                    gpui::MouseButton::Left,
                    move |_event: &gpui::MouseUpEvent, _window: &mut Window, cx: &mut App| {
                        let _ = release_state.borrow_mut().keyboard_release(note);
                        let _ = release_weak.update(cx, |_, cx| cx.notify());
                    },
                )
                .on_mouse_up_out(
                    gpui::MouseButton::Left,
                    move |_event: &gpui::MouseUpEvent, _window: &mut Window, cx: &mut App| {
                        let _ = release_out_state.borrow_mut().keyboard_release(note);
                        let _ = release_out_weak.update(cx, |_, cx| cx.notify());
                    },
                );
            key_layer = key_layer.child(key_div);
        }
        let pressed_label = if pressed.is_empty() {
            "押下なし".to_string()
        } else {
            pressed
                .iter()
                .map(|n| name(*n))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let state = self.state.clone();
        let weak2 = weak.clone();
        div()
            .id("screen-keyboard-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .w_full()
            .flex()
            .flex_col()
            .bg(rgb(tokens.background))
            .font(ui_font())
            .text_color(rgb(tokens.text))
            .child(
                div()
                    .w_full()
                    .px(px(tokens.spacing_md))
                    .pt(px(tokens.spacing_xs))
                    .child(key_layer),
            )
            .child(
                div()
                    .w_full()
                    .px(px(tokens.spacing_md))
                    .py(px(2.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(tokens.spacing_sm))
                    .child(
                        div()
                            .font(ui_font_weight(500.0))
                            .text_size(px(tokens.font_size_sm))
                            .text_color(rgb(if pressed.is_empty() {
                                tokens.text_muted
                            } else {
                                tokens.accent
                            }))
                            .child(pressed_label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .text_size(px(tokens.font_size_sm))
                            .text_color(rgb(tokens.text_muted))
                            .child(midi_status),
                    )
                    .child(compact_tool_button(
                        "kbd-all-notes-off",
                        "全て離す",
                        &tokens,
                        false,
                        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                            state.borrow_mut().keyboard_release_all();
                            let _ = weak2.update(cx, |_, cx| cx.notify());
                        },
                    )),
            )
    }
}

/// Retro パネル（Center）: ピアノロール MIDI＋SFZ 音源＋ビット低減。
pub struct RetroViewPanel {
    state: SharedState,
    message: Rc<RefCell<String>>,
    focus_handle: FocusHandle,
}

impl RetroViewPanel {
    fn new(state: SharedState, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            state,
            message: Rc::new(RefCell::new(String::new())),
            focus_handle: cx.focus_handle(),
        }
    }
}

impl EventEmitter<PanelEvent> for RetroViewPanel {}

impl Focusable for RetroViewPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for RetroViewPanel {
    fn panel_name(&self) -> &'static str {
        "RetroViewPanel"
    }
}

impl Panel for RetroViewPanel {
    fn tab_name(&self, _cx: &App) -> Option<gpui::SharedString> {
        Some("パターン / SFZ".into())
    }
    fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        "パターン / SFZ"
    }
}

impl Render for RetroViewPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (
            tokens,
            rects,
            selected_note,
            max_tick,
            bit_on,
            bit_params,
            pattern_steps,
            pattern_selected,
            sfz_path,
            error,
            bpm,
            active_count,
        ) = {
            let guard = self.state.borrow();
            let tokens = ThemeTokens::for_theme(guard.theme());
            let mut rects = Vec::new();
            let mut selected_note = None;
            let mut max_tick = 1_920_i64;
            let mut bit_on = false;
            let mut bit_params = None;
            let mut pattern_steps: [(bool, u8, u8); 16] = [(false, 60, 100); 16];
            let mut pattern_selected = 0usize;
            let mut sfz_path: Option<String> = None;
            let mut error: Option<String> = None;
            let mut bpm = 120_i64;
            let mut active_count = 0usize;
            if let Some(retro) = guard.retro_state() {
                let pattern = retro.pattern();
                for (i, step) in pattern.steps().iter().enumerate() {
                    pattern_steps[i] = (step.on, step.note, step.velocity);
                }
                pattern_selected = retro.pattern_selected_step();
                active_count = pattern.active_count();
                bpm = pattern.bpm() as i64;
                let notes = retro.notes();
                selected_note = retro.selected_note();
                let max_end = notes.iter().map(|n| n.end_tick().get()).max().unwrap_or(0);
                max_tick = ((max_end + 480).max(1_920) + 479) / 480 * 480;
                let viewport = PianoRollViewport {
                    min_tick: 0,
                    max_tick,
                    min_pitch: PIANO_ROLL_MIN_PITCH,
                    max_pitch: PIANO_ROLL_MAX_PITCH,
                    width: PIANO_ROLL_VIEW_WIDTH,
                    height: PIANO_ROLL_VIEW_HEIGHT,
                };
                rects = layout_notes(&notes, &viewport);
                sfz_path = retro.sfz_path().map(|p| p.display().to_string());
                if let Some(p) = retro.bit_reduction() {
                    bit_on = true;
                    bit_params = Some((p.bit_depth, p.target_sample_rate));
                }
                error = retro.last_error().map(str::to_string);
            }
            (
                tokens,
                rects,
                selected_note,
                max_tick,
                bit_on,
                bit_params,
                pattern_steps,
                pattern_selected,
                sfz_path,
                error,
                bpm,
                active_count,
            )
        };
        let notes_empty = rects.is_empty();
        let weak = cx.weak_entity();
        let state = self.state.clone();
        let canvas_tokens = tokens;
        let canvas_rects = rects;
        let canvas_selected = selected_note;
        let canvas_max_tick = max_tick;
        let piano_canvas = canvas(
            move |_bounds, _window, _cx| {
                (
                    canvas_rects,
                    canvas_selected,
                    canvas_max_tick,
                    canvas_tokens,
                )
            },
            move |bounds, (rects, selected, max_tick, tokens), window, _cx| {
                window.paint_quad(fill(bounds, rgb(tokens.background)));
                let rows = (PIANO_ROLL_MAX_PITCH - PIANO_ROLL_MIN_PITCH + 1) as f32;
                for pitch in PIANO_ROLL_MIN_PITCH..=PIANO_ROLL_MAX_PITCH {
                    if matches!(pitch % 12, 1 | 3 | 6 | 8 | 10) {
                        let row_from_top = (PIANO_ROLL_MAX_PITCH - pitch) as f32;
                        let y = bounds.top() + bounds.size.height * (row_from_top / rows);
                        let height = bounds.size.height * (1.0 / rows);
                        window.paint_quad(fill(
                            Bounds {
                                origin: point(bounds.left(), y),
                                size: size(bounds.size.width, height),
                            },
                            rgb(tokens.surface_alt),
                        ));
                    }
                }
                let span = max_tick.max(1) as f32;
                let mut tick = 0_i64;
                while tick <= max_tick {
                    let x = bounds.left() + bounds.size.width * (tick as f32 / span);
                    let thickness = if tick % 1_920 == 0 { px(2.0) } else { px(1.0) };
                    window.paint_quad(fill(
                        Bounds {
                            origin: point(x, bounds.top()),
                            size: size(thickness, bounds.size.height),
                        },
                        rgb(tokens.border),
                    ));
                    tick += 480;
                }
                for rect in rects.iter() {
                    let x = bounds.left()
                        + bounds.size.width * ((rect.x / PIANO_ROLL_VIEW_WIDTH) as f32);
                    let y = bounds.top()
                        + bounds.size.height * ((rect.y / PIANO_ROLL_VIEW_HEIGHT) as f32);
                    let width = (bounds.size.width * ((rect.width / PIANO_ROLL_VIEW_WIDTH) as f32))
                        .max(px(2.0));
                    let height = (bounds.size.height
                        * ((rect.height / PIANO_ROLL_VIEW_HEIGHT) as f32))
                        .max(px(2.0));
                    let color = if selected == Some(rect.id) {
                        tokens.accent
                    } else {
                        tokens.text_muted
                    };
                    window.paint_quad(fill(
                        Bounds {
                            origin: point(x, y),
                            size: size(width, height),
                        },
                        rgb(color),
                    ));
                }
            },
        );

        // SFZ パスバー（上部）: パス表示＋開く/解除。
        let sfz_present = sfz_path.is_some();
        let sfz_bar = div()
            .w_full()
            .min_h(px(36.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(tokens.spacing_sm))
            .px(px(tokens.spacing_md))
            .py(px(tokens.spacing_xs))
            .bg(rgb(tokens.surface))
            .border_b_1()
            .border_color(rgb(tokens.border))
            .child(
                div()
                    .font(ui_font_weight(600.0))
                    .text_size(px(tokens.font_size_sm))
                    .text_color(rgb(tokens.text_muted))
                    .child("SFZ 音源"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .font(mono_font())
                    .text_size(px(tokens.font_size_sm))
                    .text_color(rgb(if sfz_present {
                        tokens.text
                    } else {
                        tokens.text_muted
                    }))
                    .child(
                        sfz_path
                            .clone()
                            .unwrap_or_else(|| "未指定 — .sfz を開いて音源を選択".to_string()),
                    ),
            )
            .child(compact_tool_button(
                "retro-open-sfz",
                "SFZを開く",
                &tokens,
                false,
                open_file_click!(
                    state.clone(),
                    weak.clone(),
                    self.message.clone(),
                    "SFZ 音源を開く",
                    |s: &mut ShellState, p: &std::path::Path| s.set_retro_sfz_file(p)
                ),
            ))
            .child(compact_tool_button(
                "retro-clear-sfz",
                "解除",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.clear_sfz"),
            ));

        let toolbar = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(tokens.spacing_sm))
            .px(px(tokens.spacing_md))
            .py(px(tokens.spacing_xs))
            .child(compact_tool_button(
                "retro-add-note",
                "ノート追加",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.add_note"),
            ))
            .child(compact_tool_button(
                "retro-delete-note",
                "ノート削除",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.delete_note"),
            ))
            .child(compact_icon_tool_button(
                "retro-undo",
                IconKind::Undo,
                "元に戻す",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.undo"),
            ))
            .child(compact_icon_tool_button(
                "retro-redo",
                IconKind::Redo,
                "やり直し",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.redo"),
            ))
            .child(compact_icon_tool_button(
                "retro-play",
                IconKind::Play,
                "再生",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "transport.play"),
            ))
            .child(compact_icon_tool_button(
                "retro-stop",
                IconKind::Stop,
                "停止",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "transport.stop"),
            ));

        let bit_status_color = if bit_on {
            tokens.success
        } else {
            tokens.text_muted
        };
        let bit_row = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(tokens.spacing_sm))
            .px(px(tokens.spacing_md))
            .py(px(tokens.spacing_xs))
            .child(
                div()
                    .h(px(24.0))
                    .px(px(tokens.spacing_sm))
                    .flex()
                    .items_center()
                    .gap(px(tokens.space_2))
                    .rounded(px(tokens.radius))
                    .bg(rgb(if bit_on {
                        mix_color(tokens.success, tokens.surface, 0.12)
                    } else {
                        tokens.surface
                    }))
                    .border_1()
                    .border_color(rgb(if bit_on {
                        tokens.success
                    } else {
                        tokens.border
                    }))
                    .child(
                        div()
                            .size(px(6.0))
                            .rounded(px(tokens.radius_pill))
                            .bg(rgb(bit_status_color)),
                    )
                    .child(
                        div()
                            .font(ui_font_weight(600.0))
                            .text_size(px(tokens.font_size_sm))
                            .text_color(rgb(bit_status_color))
                            .child(if bit_on {
                                "ビット低減: ON"
                            } else {
                                "ビット低減: OFF"
                            }),
                    ),
            )
            .child(compact_tool_button(
                "retro-toggle-bit-reduction",
                if bit_on {
                    "ビット低減をOFFにする"
                } else {
                    "ビット低減をONにする"
                },
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.toggle_bit_reduction"),
            ))
            .when_some(bit_params, |this, (depth, rate)| {
                this.child(
                    div()
                        .font(mono_font())
                        .text_size(px(tokens.font_size_sm))
                        .text_color(rgb(tokens.text_muted))
                        .child(format!("{depth} bit / {rate} Hz")),
                )
            });

        let (sel_on, sel_note, sel_vel) = pattern_steps[pattern_selected];
        let status_line = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(tokens.spacing_sm))
            .px(px(tokens.spacing_md))
            .py(px(tokens.spacing_xs))
            .child(
                div()
                    .font(ui_font_weight(600.0))
                    .text_size(px(tokens.font_size_sm))
                    .text_color(rgb(tokens.text))
                    .child(format!(
                        "選択ステップ {:02} · {} · ベロシティ {} · {}",
                        pattern_selected + 1,
                        crate::keyboard::note_name(sel_note),
                        sel_vel,
                        if sel_on { "ON" } else { "OFF" }
                    )),
            )
            .child(badge(format!("ON {}/16", active_count), &tokens))
            .child(badge(format!("{bpm} BPM"), &tokens));

        const STEP_IDS: [&str; 16] = [
            "retro-step-0",
            "retro-step-1",
            "retro-step-2",
            "retro-step-3",
            "retro-step-4",
            "retro-step-5",
            "retro-step-6",
            "retro-step-7",
            "retro-step-8",
            "retro-step-9",
            "retro-step-10",
            "retro-step-11",
            "retro-step-12",
            "retro-step-13",
            "retro-step-14",
            "retro-step-15",
        ];
        let mut pattern_grid = div()
            .w_full()
            .flex()
            .flex_row()
            .gap(px(tokens.spacing_xs))
            .px(px(tokens.spacing_md))
            .py(px(tokens.spacing_xs));
        for (index, (on, note, velocity)) in pattern_steps.iter().enumerate() {
            let cmd = format!("retro.pattern_toggle.{index}");
            let st = state.clone();
            let wk = weak.clone();
            let selected = pattern_selected == index;
            let bg = if *on {
                tokens.accent
            } else if selected {
                tokens.accent_soft
            } else {
                tokens.surface_alt
            };
            let fg = if *on {
                tokens.on_accent
            } else if selected {
                tokens.accent
            } else {
                tokens.text
            };
            let border = if *on || selected {
                tokens.accent
            } else {
                tokens.border
            };
            let focus = tokens.focus;
            let note_name = crate::keyboard::note_name(*note);
            let state_text = if *on { "ON" } else { "OFF" };
            let aria = format!(
                "ステップ {:02} {} ベロシティ {} {}",
                index + 1,
                note_name,
                velocity,
                state_text
            );
            let pad = div()
                .id(STEP_IDS[index])
                .aria_label(aria)
                .aria_selected(selected)
                .flex_1()
                .min_w(px(34.0))
                .h(px(58.0))
                .px(px(2.0))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(1.0))
                .rounded(px(tokens.radius))
                .bg(rgb(bg))
                .border_1()
                .border_color(rgb(border))
                .when(selected, |this| {
                    this.border_2().border_color(rgb(tokens.accent))
                })
                .cursor_pointer()
                .focusable()
                .focus_visible(move |style| style.border_2().border_color(rgb(focus)))
                .text_color(rgb(fg))
                .child(
                    div()
                        .font(mono_font())
                        .text_size(px(11.0))
                        .line_height(relative(1.0))
                        .text_color(rgb(fg))
                        .child(format!("{:02}", index + 1)),
                )
                .child(
                    div()
                        .font(display_font())
                        .text_size(px(tokens.font_size))
                        .line_height(relative(1.0))
                        .text_color(rgb(fg))
                        .child(note_name),
                )
                .child(
                    div()
                        .font(mono_font())
                        .text_size(px(11.0))
                        .line_height(relative(1.0))
                        .text_color(rgb(fg))
                        .child(format!("v{velocity}")),
                )
                .child(
                    div()
                        .font(ui_font_weight(600.0))
                        .text_size(px(11.0))
                        .line_height(relative(1.0))
                        .text_color(rgb(fg))
                        .child(state_text),
                )
                .on_click(move |_event, _window, cx| {
                    let _ = st.borrow_mut().execute_command(&cmd);
                    let _ = wk.update(cx, |_, cx| cx.notify());
                });
            pattern_grid = pattern_grid.child(pad);
        }
        let pattern_buttons = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(tokens.spacing_xs))
            .px(px(tokens.spacing_md))
            .pb(px(tokens.spacing_xs))
            .child(compact_tool_button(
                "retro-pattern-clear",
                "パターンクリア",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.pattern_clear"),
            ))
            .child(compact_tool_button(
                "retro-pattern-undo",
                "パターンUndo",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.pattern_undo"),
            ))
            .child(compact_tool_button(
                "retro-pattern-redo",
                "パターンRedo",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.pattern_redo"),
            ))
            .child(compact_tool_button(
                "retro-pattern-note-down",
                "音高-",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.pattern_note_down"),
            ))
            .child(compact_tool_button(
                "retro-pattern-note-up",
                "音高+",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.pattern_note_up"),
            ))
            .child(compact_tool_button(
                "retro-pattern-velocity-down",
                "Vel-",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.pattern_velocity_down"),
            ))
            .child(compact_tool_button(
                "retro-pattern-velocity-up",
                "Vel+",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.pattern_velocity_up"),
            ))
            .child(compact_tool_button(
                "retro-pattern-preview",
                "パターン試聴(SFZ)",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.pattern_preview"),
            ));
        let message = self.message.borrow().clone();
        let pattern_section = div()
            .w_full()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(rgb(tokens.border))
            .child(status_line)
            .child(pattern_grid)
            .child(pattern_buttons);
        div()
            .id("retro-view-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(tokens.background))
            .font(ui_font())
            .text_color(rgb(tokens.text))
            .child(sfz_bar)
            .child(
                toolbar
                    .bg(rgb(tokens.surface))
                    .border_b_1()
                    .border_color(rgb(tokens.border)),
            )
            .child(
                bit_row
                    .bg(rgb(tokens.background))
                    .border_b_1()
                    .border_color(rgb(tokens.border)),
            )
            .child(pattern_section)
            .when_some(error, |this, e| {
                this.child(
                    div()
                        .w_full()
                        .px(px(tokens.spacing_md))
                        .py(px(tokens.spacing_xs))
                        .child(banner(BannerKind::Danger, e, &tokens)),
                )
            })
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h(px(100.0))
                    .px(px(tokens.spacing_md))
                    .py(px(tokens.spacing_sm))
                    .child(
                        div()
                            .size_full()
                            .rounded(px(tokens.radius_panel))
                            .border_1()
                            .border_color(rgb(tokens.border))
                            .overflow_hidden()
                            .child(if notes_empty {
                                empty_state(
                                    "ピアノロールにノートがありません",
                                    "「音符追加」または 16 ステップパッドを ON にして開始します。",
                                    &tokens,
                                )
                            } else {
                                div().size_full().child(piano_canvas)
                            }),
                    ),
            )
            .when(!message.is_empty(), |this| {
                this.child(
                    div()
                        .w_full()
                        .px(px(tokens.spacing_md))
                        .pb(px(tokens.spacing_sm))
                        .child(text_label(message, &tokens, TextKind::Muted)),
                )
            })
    }
}

/// 後続タスクで実装されるコンテナのプレースホルダパネル。
pub struct PlaceholderPanel {
    name: &'static str,
    title_text: &'static str,
    body: String,
    focus_handle: FocusHandle,
}

impl PlaceholderPanel {
    fn new(
        name: &'static str,
        title: &'static str,
        body: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            name,
            title_text: title,
            body,
            focus_handle: cx.focus_handle(),
        }
    }
}

impl EventEmitter<PanelEvent> for PlaceholderPanel {}

impl Focusable for PlaceholderPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for PlaceholderPanel {
    fn panel_name(&self) -> &'static str {
        self.name
    }
}

impl Panel for PlaceholderPanel {
    fn tab_name(&self, _cx: &App) -> Option<gpui::SharedString> {
        Some(self.title_text.into())
    }
    fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.title_text
    }
}

impl Render for PlaceholderPanel {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = ThemeTokens::dark();
        div()
            .id("placeholder-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(tokens.background))
            .font(ui_font())
            .text_color(rgb(tokens.text))
            .child(
                div()
                    .p(px(tokens.spacing_md))
                    .flex()
                    .flex_col()
                    .gap(px(tokens.spacing_sm))
                    .child(empty_state(self.title_text, self.body.clone(), &tokens))
                    .child(text_label(
                        "コンテナはプロファイルから遅延初期化されています。",
                        &tokens,
                        TextKind::Muted,
                    )),
            )
    }
}

/// 再生ポンプから再描画を通知するためのパネル弱ハンドル。
#[derive(Default, Clone)]
struct PanelWeaks {
    waveform: Option<WeakEntity<AudioWaveformPanel>>,
    inspector: Option<WeakEntity<AudioInspectorPanel>>,
    score: Option<WeakEntity<ScoreViewPanel>>,
    daw_timeline: Option<WeakEntity<DawTimelinePanel>>,
    daw_mixer: Option<WeakEntity<DawMixerPanel>>,
    daw_piano_roll: Option<WeakEntity<DawPianoRollPanel>>,
    daw_plugin_rack: Option<WeakEntity<DawPluginRackPanel>>,
    daw_bit_reduction: Option<WeakEntity<DawBitReductionPanel>>,
    retro_view: Option<WeakEntity<RetroViewPanel>>,
    keyboard: Option<WeakEntity<ScreenKeyboardPanel>>,
}

/// DockArea シェル。
pub struct ShellView {
    state: SharedState,
    dock_area: Entity<DockArea>,
    _skin: Rc<DockSkin>,
    focus_handle: FocusHandle,
    pump_running: bool,
    panel_weaks: PanelWeaks,
}

impl ShellView {
    /// シェルを作り、現在プロファイルのパネルで Dock を構築する。
    pub fn new(state: SharedState, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let _ = state.borrow_mut().seed_daw_demo_timeline();
        let (dock_area, skin) = DockSkin::dock_area("main", Some(1), window, cx);
        let mut shell = Self {
            state,
            dock_area,
            _skin: skin,
            focus_handle: cx.focus_handle(),
            pump_running: false,
            panel_weaks: PanelWeaks::default(),
        };
        // 未保存の編集がある場合はウィンドウ終了を止め、確認表示へ回す。
        {
            let state = shell.state.clone();
            let weak = cx.weak_entity();
            window.on_window_should_close(cx, move |_window, cx| {
                let (allow, close_editors) = {
                    let mut guard = state.borrow_mut();
                    let allow = guard.should_allow_window_close();
                    (allow, allow)
                };
                if close_editors {
                    state.borrow_mut().close_all_editors();
                }
                if !allow {
                    let _ = weak.update(cx, |_, cx| cx.notify());
                }
                allow
            });
        }
        // 自動保存ポンプ: 定期的に未保存編集を観測し、間隔が来たら書き出す。
        {
            let pump_state = shell.state.clone();
            cx.spawn(async move |weak, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(5)).await;
                    let result = weak.update(cx, |_, cx| {
                        let saved = pump_state
                            .borrow_mut()
                            .autosave_if_due_now()
                            .unwrap_or(false);
                        if saved {
                            cx.notify();
                        }
                    });
                    if result.is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        shell.rebuild_layout(window, cx);
        shell
    }

    fn make_panel(
        panel_id: &'static str,
        title: &'static str,
        state: &SharedState,
        window: &mut Window,
        cx: &mut Context<Self>,
        weaks: &mut PanelWeaks,
    ) -> std::sync::Arc<dyn gpui_component::dock::BasePanelView> {
        match panel_kind(panel_id) {
            PanelKind::AudioWaveform => {
                let panel = cx.new(|cx| AudioWaveformPanel::new(state.clone(), window, cx));
                weaks.waveform = Some(panel.downgrade());
                panel_handle(panel)
            }
            PanelKind::AudioInspector => {
                let panel = cx.new(|cx| AudioInspectorPanel::new(state.clone(), window, cx));
                weaks.inspector = Some(panel.downgrade());
                panel_handle(panel)
            }
            PanelKind::ScoreView => {
                let panel = cx.new(|cx| ScoreViewPanel::new(state.clone(), window, cx));
                weaks.score = Some(panel.downgrade());
                panel_handle(panel)
            }
            PanelKind::DawTimeline => {
                let panel = cx.new(|cx| DawTimelinePanel::new(state.clone(), window, cx));
                weaks.daw_timeline = Some(panel.downgrade());
                panel_handle(panel)
            }
            PanelKind::DawMixer => {
                let panel = cx.new(|cx| DawMixerPanel::new(state.clone(), window, cx));
                weaks.daw_mixer = Some(panel.downgrade());
                panel_handle(panel)
            }
            PanelKind::DawPianoRoll => {
                let panel = cx.new(|cx| DawPianoRollPanel::new(state.clone(), window, cx));
                weaks.daw_piano_roll = Some(panel.downgrade());
                panel_handle(panel)
            }
            PanelKind::DawPluginRack => {
                let panel = cx.new(|cx| DawPluginRackPanel::new(state.clone(), window, cx));
                weaks.daw_plugin_rack = Some(panel.downgrade());
                panel_handle(panel)
            }
            PanelKind::DawBitReduction => {
                let panel = cx.new(|cx| DawBitReductionPanel::new(state.clone(), window, cx));
                weaks.daw_bit_reduction = Some(panel.downgrade());
                panel_handle(panel)
            }
            PanelKind::RetroView => {
                let panel = cx.new(|cx| RetroViewPanel::new(state.clone(), window, cx));
                weaks.retro_view = Some(panel.downgrade());
                panel_handle(panel)
            }
            PanelKind::Mad => {
                let panel = cx.new(|cx| MadPanel::new(state.clone(), window, cx));
                panel_handle(panel)
            }
            PanelKind::ScreenKeyboard => {
                let panel = cx.new(|cx| ScreenKeyboardPanel::new(state.clone(), window, cx));
                weaks.keyboard = Some(panel.downgrade());
                panel_handle(panel)
            }
            PanelKind::Placeholder => {
                let body = format!(
                    "「{title}」コンテナは後続タスクで実装されます（T5 では遅延初期化と資産境界のプレースホルダ）。"
                );
                let name: &'static str = if panel_id == "score-view" {
                    "ScorePlaceholderPanel"
                } else {
                    "PlaceholderPanel"
                };
                let panel = cx.new(|cx| PlaceholderPanel::new(name, title, body, window, cx));
                panel_handle(panel)
            }
        }
    }

    /// 現在プロファイルのマニフェストでレイアウトを再構築する。
    fn rebuild_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let profile = self.state.borrow().profile();
        let mut contributions: Vec<_> = self.state.borrow().host().panels_for_active_profile();
        // A Quiet Console の既定タブ: DAW 中央=タイムライン、下部=画面鍵盤。
        // マニフェストの所有権・寄与は変えず、表示順だけを安定ソートする。
        // KSS_VST3_AUTOLOAD=1 の撮影/検証時のみ Inspector の先頭をプラグインラックにする。
        let plugin_first = profile == Some(ProfileId::Daw)
            && std::env::var("KSS_VST3_AUTOLOAD").as_deref() == Ok("1");
        contributions.sort_by_key(|(_, c)| match (c.slot, c.panel_id) {
            (PanelSlot::Center, "daw-timeline") | (PanelSlot::Center, "score-view") => 0,
            (PanelSlot::Center, "audio-waveform") => 1,
            (PanelSlot::Center, "daw-piano-roll") => 2,
            (PanelSlot::Center, "daw-pattern") | (PanelSlot::Center, "retro-view") => 3,
            (PanelSlot::Center, "daw-mad") => 4,
            (PanelSlot::Inspector, "daw-plugin-rack") if plugin_first => 0,
            (PanelSlot::Inspector, "audio-inspector") => i32::from(plugin_first),
            (PanelSlot::Inspector, "daw-mixer") => 1 + i32::from(plugin_first),
            (PanelSlot::Inspector, "daw-plugin-rack") => 2,
            (PanelSlot::Bottom, "daw-keyboard") | (PanelSlot::Bottom, "retro-keyboard") => 0,
            (PanelSlot::Bottom, "daw-bit-reduction") => 1,
            _ => 5,
        });
        let mut weaks = PanelWeaks::default();
        let mut center = DockLayout::tabs();
        let mut inspector = DockLayout::tabs();
        let mut bottom = DockLayout::tabs();
        let mut has_center = false;
        let mut has_inspector = false;
        let mut has_bottom = false;
        for (_container, contribution) in &contributions {
            let panel = Self::make_panel(
                contribution.panel_id,
                contribution.title,
                &self.state,
                window,
                cx,
                &mut weaks,
            );
            match contribution.slot {
                PanelSlot::Center => {
                    center = center.panel_view(panel, cx);
                    has_center = true;
                }
                PanelSlot::Inspector => {
                    inspector = inspector.panel_view(panel, cx);
                    has_inspector = true;
                }
                PanelSlot::Bottom => {
                    bottom = bottom.panel_view(panel, cx);
                    has_bottom = true;
                }
                PanelSlot::Left => {
                    // T5 のマニフェストに左ドック寄与はない。中央へ寄せる。
                    center = center.panel_view(panel, cx);
                    has_center = true;
                }
            }
        }
        if !has_center {
            center = center.panel_view(
                Self::make_panel(
                    "placeholder",
                    "（パネルなし）",
                    &self.state,
                    window,
                    cx,
                    &mut weaks,
                ),
                cx,
            );
        }
        let layout = if has_inspector {
            DockLayout::h_split()
                .child(center, None)
                .child(inspector, Some(px(dimensions::INSPECTOR_WIDTH)))
        } else {
            center
        };
        let dock_area = self.dock_area.clone();
        dock_area.update(cx, |area, cx| {
            area.set_center(layout, window, cx);
        });
        if has_bottom {
            dock_area.update(cx, |area, cx| {
                area.set_dock(DockPlacement::Bottom, bottom, window, cx);
                area.set_dock_size(
                    DockPlacement::Bottom,
                    px(dimensions::BOTTOM_TRAY_HEIGHT),
                    window,
                    cx,
                );
            });
        }
        self.panel_weaks = weaks;
    }

    fn switch_profile(&mut self, profile: ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        {
            let mut guard = self.state.borrow_mut();
            if guard.activate_profile(profile).is_err() {
                return;
            }
            let _ = guard.seed_daw_demo_timeline();
        }
        self.rebuild_layout(window, cx);
        cx.notify();
    }

    fn run_command(&mut self, command: &'static str, cx: &mut Context<Self>) {
        let _ = self.state.borrow_mut().execute_command(command);
        self.notify_panels(cx);
        cx.notify();
        if command == "transport.play" {
            self.start_pump(cx);
        }
    }

    fn notify_panels(&self, cx: &mut Context<Self>) {
        if let Some(w) = &self.panel_weaks.waveform {
            let _ = w.update(cx, |_, cx| cx.notify());
        }
        if let Some(w) = &self.panel_weaks.inspector {
            let _ = w.update(cx, |_, cx| cx.notify());
        }
        if let Some(w) = &self.panel_weaks.score {
            let _ = w.update(cx, |_, cx| cx.notify());
        }
        if let Some(w) = &self.panel_weaks.daw_timeline {
            let _ = w.update(cx, |_, cx| cx.notify());
        }
        if let Some(w) = &self.panel_weaks.daw_mixer {
            let _ = w.update(cx, |_, cx| cx.notify());
        }
        if let Some(w) = &self.panel_weaks.daw_piano_roll {
            let _ = w.update(cx, |_, cx| cx.notify());
        }
        if let Some(w) = &self.panel_weaks.daw_plugin_rack {
            let _ = w.update(cx, |_, cx| cx.notify());
        }
        if let Some(w) = &self.panel_weaks.daw_bit_reduction {
            let _ = w.update(cx, |_, cx| cx.notify());
        }
        if let Some(w) = &self.panel_weaks.retro_view {
            let _ = w.update(cx, |_, cx| cx.notify());
        }
        if let Some(w) = &self.panel_weaks.keyboard {
            let _ = w.update(cx, |_, cx| cx.notify());
        }
    }

    /// 再生位置を進めるポンプ。実時間出力接続時は位置同期のみ行い
    /// （レンダとデバイス出力はポンプスレッド／cpal コールバック）、
    /// 未接続時はエンジンのバッファ再生で位置を進める。
    fn start_pump(&mut self, cx: &mut Context<Self>) {
        if self.pump_running {
            return;
        }
        self.pump_running = true;
        let state = self.state.clone();
        let weaks = self.panel_weaks.clone();
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let mut stop = false;
                let result = weak.update(cx, |shell, cx| {
                    let _ = state.borrow_mut().tick_preview(2_400);
                    let playing = state.borrow().host().transport().playing;
                    if let Some(w) = &weaks.waveform {
                        let _ = w.update(cx, |_, cx| cx.notify());
                    }
                    if let Some(w) = &weaks.inspector {
                        let _ = w.update(cx, |_, cx| cx.notify());
                    }
                    if let Some(w) = &weaks.score {
                        let _ = w.update(cx, |_, cx| cx.notify());
                    }
                    if let Some(w) = &weaks.daw_timeline {
                        let _ = w.update(cx, |_, cx| cx.notify());
                    }
                    if let Some(w) = &weaks.daw_mixer {
                        let _ = w.update(cx, |_, cx| cx.notify());
                    }
                    if let Some(w) = &weaks.daw_piano_roll {
                        let _ = w.update(cx, |_, cx| cx.notify());
                    }
                    if let Some(w) = &weaks.daw_plugin_rack {
                        let _ = w.update(cx, |_, cx| cx.notify());
                    }
                    if let Some(w) = &weaks.daw_bit_reduction {
                        let _ = w.update(cx, |_, cx| cx.notify());
                    }
                    if let Some(w) = &weaks.retro_view {
                        let _ = w.update(cx, |_, cx| cx.notify());
                    }
                    if let Some(w) = &weaks.keyboard {
                        let _ = w.update(cx, |_, cx| cx.notify());
                    }
                    if !playing {
                        shell.pump_running = false;
                        stop = true;
                    }
                    cx.notify();
                });
                if result.is_err() || stop {
                    break;
                }
            }
        })
        .detach();
    }
}

impl Render for ShellView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let show_wordmark = window.viewport_size().width / px(1.0) >= 1120.0;
        let (tokens, theme, profile, position, playing, exit_pending, unsaved_hint, project_name) = {
            let guard = self.state.borrow();
            let project_name = guard
                .project_path()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "新規プロジェクト.kssproj".to_string());
            (
                ThemeTokens::for_theme(guard.theme()),
                guard.theme(),
                guard.profile(),
                guard.host().transport().position.get(),
                guard.host().transport().playing,
                guard.exit_confirmation_pending(),
                guard.has_unsaved_hint(),
                project_name,
            )
        };
        let weak = cx.weak_entity();
        let state = self.state.clone();
        let profile_button = |id: &'static str,
                              label: &'static str,
                              p: ProfileId,
                              weak: WeakEntity<ShellView>,
                              tokens: ThemeTokens,
                              current: Option<ProfileId>| {
            let weak = weak.clone();
            compact_tool_button(
                id,
                label,
                &tokens,
                current == Some(p),
                move |_ev, window, cx| {
                    let _ = weak.update(cx, |shell, cx| shell.switch_profile(p, window, cx));
                },
            )
        };
        let theme_label = match theme.as_str() {
            "light" => "テーマ: ライト",
            "retro" => "テーマ: レトロ",
            _ => "テーマ: ダーク",
        };
        let next_theme = match theme.as_str() {
            "dark" => ThemeRef::LIGHT,
            "light" => ThemeRef::RETRO,
            _ => ThemeRef::DARK,
        };
        let play_state = state.clone();
        let play_weak_shell = weak.clone();
        let brand_mark = div()
            .size(px(28.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(tokens.radius_panel))
            .bg(rgb(tokens.surface_alt))
            .border_1()
            .border_color(rgb(tokens.border))
            .font(ui_font_weight(600.0))
            .text_size(px(tokens.font_size))
            .text_color(rgb(tokens.text))
            .child("K");
        let brand_name = div()
            .font(ui_font_weight(600.0))
            .text_size(px(tokens.font_size))
            .line_height(relative(1.1))
            .text_color(rgb(tokens.text))
            .child("Kernel Sound Studio");
        let position_block = div()
            .flex()
            .flex_none()
            .flex_col()
            .items_start()
            .justify_center()
            .child(
                div()
                    .font(display_font())
                    .text_size(px(tokens.font_size_2xl))
                    .line_height(relative(1.0))
                    .text_color(rgb(tokens.text))
                    .child(format_timecode(position, DEFAULT_SAMPLE_RATE)),
            )
            .child(
                div()
                    .mt(px(2.0))
                    .font(mono_font())
                    .text_size(px(tokens.font_size_sm))
                    .line_height(relative(1.0))
                    .text_color(rgb(tokens.text_muted))
                    .child(format!("{} samples", format_samples(position))),
            );
        let save_fg = if unsaved_hint {
            tokens.accent
        } else {
            tokens.text_muted
        };
        let save_bg = if unsaved_hint {
            tokens.accent_soft
        } else {
            tokens.surface_alt
        };
        let save_border = if unsaved_hint {
            tokens.accent
        } else {
            tokens.border
        };
        let save_pill = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(tokens.space_2))
            .h(px(dimensions::BUTTON_HEIGHT))
            .px(px(tokens.spacing_md))
            .rounded(px(tokens.radius))
            .bg(rgb(save_bg))
            .border_1()
            .border_color(rgb(save_border))
            .font(ui_font_weight(500.0))
            .text_size(px(tokens.font_size_sm))
            .text_color(rgb(save_fg))
            .child(if unsaved_hint {
                "未保存の変更あり"
            } else {
                "保存済み"
            });
        let playing_chip = div()
            .h(px(dimensions::BUTTON_HEIGHT))
            .px(px(tokens.spacing_md))
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(tokens.radius))
            .bg(rgb(tokens.accent_soft))
            .border_1()
            .border_color(rgb(tokens.accent))
            .font(ui_font_weight(600.0))
            .text_size(px(tokens.font_size_sm))
            .text_color(rgb(tokens.accent))
            .child("再生中");
        let topbar = div()
            .h(px(dimensions::TOPBAR_HEIGHT))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(tokens.spacing_md))
            .px(px(tokens.spacing_lg))
            .bg(rgb(tokens.surface))
            .border_b_1()
            .border_color(rgb(tokens.border))
            .overflow_hidden()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(tokens.spacing_md))
                    .child(brand_mark)
                    .when(show_wordmark, |this| this.child(brand_name))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_none()
                            .items_center()
                            .gap(px(2.0))
                            .h(px(34.0))
                            .p(px(2.0))
                            .rounded(px(tokens.radius_panel))
                            .bg(rgb(tokens.background))
                            .border_1()
                            .border_color(rgb(tokens.border))
                            .child(profile_button(
                                "profile-daw",
                                "DAW",
                                ProfileId::Daw,
                                weak.clone(),
                                tokens,
                                profile,
                            ))
                            .child(profile_button(
                                "profile-score",
                                "Score",
                                ProfileId::Score,
                                weak.clone(),
                                tokens,
                                profile,
                            )),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap(px(tokens.space_2))
                    .child(icon_tool_button(
                        "shell-undo",
                        IconKind::Undo,
                        "元に戻す",
                        &tokens,
                        false,
                        {
                            let weak = weak.clone();
                            move |_ev, _window, cx| {
                                let _ = weak
                                    .update(cx, |shell, cx| shell.run_command("audio.undo", cx));
                            }
                        },
                    ))
                    .child(icon_tool_button(
                        "shell-redo",
                        IconKind::Redo,
                        "やり直し",
                        &tokens,
                        false,
                        {
                            let weak = weak.clone();
                            move |_ev, _window, cx| {
                                let _ = weak
                                    .update(cx, |shell, cx| shell.run_command("audio.redo", cx));
                            }
                        },
                    ))
                    .child(separator_vertical(&tokens))
                    .child(primary_icon_tool_button(
                        "shell-play",
                        IconKind::Play,
                        if playing { "再生中" } else { "再生" },
                        &tokens,
                        playing,
                        {
                            let weak = weak.clone();
                            move |_ev, _window, cx| {
                                let _ = weak.update(cx, |shell, cx| {
                                    shell.run_command("transport.play", cx)
                                });
                            }
                        },
                    ))
                    .child(icon_tool_button(
                        "shell-stop",
                        IconKind::Stop,
                        "停止",
                        &tokens,
                        false,
                        {
                            let weak = weak.clone();
                            move |_ev, _window, cx| {
                                let _ = weak.update(cx, |shell, cx| {
                                    shell.run_command("transport.stop", cx)
                                });
                            }
                        },
                    ))
                    .child(separator_vertical(&tokens))
                    .child(position_block),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap(px(tokens.space_2))
                    .when(playing, |this| this.child(playing_chip))
                    .child(save_pill)
                    .child(icon_tool_button(
                        "shell-theme",
                        IconKind::Theme,
                        format!("テーマ切替（現在: {theme_label}）"),
                        &tokens,
                        false,
                        {
                            let state = state.clone();
                            let weak = weak.clone();
                            move |_ev, _window, cx| {
                                {
                                    let mut guard = state.borrow_mut();
                                    guard.set_theme(next_theme);
                                }
                                apply_component_theme(cx, next_theme);
                                let _ = weak.update(cx, |_, cx| cx.notify());
                            }
                        },
                    ))
                    .child(compact_tool_button(
                        "shell-exit",
                        "終了",
                        &tokens,
                        false,
                        {
                            let state = state.clone();
                            let weak = weak.clone();
                            move |_ev, _window, cx| {
                                let exit_now = state.borrow_mut().request_exit();
                                if exit_now {
                                    state.borrow_mut().close_all_editors();
                                    cx.quit();
                                } else {
                                    let _ = weak.update(cx, |_, cx| cx.notify());
                                }
                            }
                        },
                    )),
            );
        div()
            .id("kss-shell")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(tokens.background))
            .font(ui_font())
            .text_color(rgb(tokens.text))
            .on_action(move |_: &PlayPause, _window: &mut Window, cx: &mut App| {
                let _ = play_state.borrow_mut().execute_command("transport.play");
                let _ = play_weak_shell.update(cx, |shell, cx| {
                    shell.notify_panels(cx);
                    shell.start_pump(cx);
                    cx.notify();
                });
            })
            .on_action({
                let state = state.clone();
                let weak = weak.clone();
                move |_: &StopPlayback, _window: &mut Window, cx: &mut App| {
                    let _ = state.borrow_mut().execute_command("transport.stop");
                    let _ = weak.update(cx, |shell, cx| shell.notify_panels(cx));
                }
            })
            .on_action({
                let state = state.clone();
                let weak = weak.clone();
                move |_: &UndoEdit, _window: &mut Window, cx: &mut App| {
                    let _ = state.borrow_mut().execute_command("audio.undo");
                    let _ = weak.update(cx, |shell, cx| shell.notify_panels(cx));
                }
            })
            .on_action({
                let state = state.clone();
                let weak = weak.clone();
                move |_: &RedoEdit, _window: &mut Window, cx: &mut App| {
                    let _ = state.borrow_mut().execute_command("audio.redo");
                    let _ = weak.update(cx, |shell, cx| shell.notify_panels(cx));
                }
            })
            .on_action({
                let state = state.clone();
                let weak = weak.clone();
                move |_: &TrimEnd, _window: &mut Window, cx: &mut App| {
                    let _ = state.borrow_mut().execute_command("audio.trim_end");
                    let _ = weak.update(cx, |shell, cx| shell.notify_panels(cx));
                }
            })
            .on_action({
                let state = state.clone();
                let weak = weak.clone();
                move |_: &ApplyFade, _window: &mut Window, cx: &mut App| {
                    let _ = state.borrow_mut().execute_command("audio.apply_fade");
                    let _ = weak.update(cx, |shell, cx| shell.notify_panels(cx));
                }
            })
            .child(topbar)
            .when(exit_pending, |this| {
                this.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(tokens.spacing_xs))
                        .px(px(tokens.spacing_md))
                        .py(px(tokens.spacing_xs))
                        .bg(rgb(tokens.surface))
                        .border_b_1()
                        .border_color(rgb(tokens.border))
                        .child(banner(
                            BannerKind::Warn,
                            "未保存の変更があります。終了しますか？",
                            &tokens,
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_end()
                                .gap(px(tokens.spacing_sm))
                                .child(compact_tool_button(
                                    "exit-save",
                                    "保存して終了",
                                    &tokens,
                                    false,
                                    {
                                        let state = state.clone();
                                        move |_ev, _window, cx| {
                                            let path = state
                                                .borrow()
                                                .project_path()
                                                .map(|p| p.to_path_buf());
                                            match path {
                                                Some(p) => {
                                                    if state
                                                        .borrow_mut()
                                                        .save_project_file(&p)
                                                        .is_ok()
                                                    {
                                                        cx.quit();
                                                    }
                                                }
                                                None => {
                                                    let rx = cx.prompt_for_new_path(
                                                        &dialog_dir(),
                                                        Some("untitled.kssproj"),
                                                    );
                                                    let st = state.clone();
                                                    cx.spawn(async move |cx| {
                                                        if let Ok(Ok(Some(p))) = rx.await
                                                            && st
                                                                .borrow_mut()
                                                                .save_project_file(&p)
                                                                .is_ok()
                                                        {
                                                            cx.update(|cx| cx.quit());
                                                        }
                                                    })
                                                    .detach();
                                                }
                                            }
                                        }
                                    },
                                ))
                                .child(compact_tool_button(
                                    "exit-discard",
                                    "保存せず終了",
                                    &tokens,
                                    false,
                                    {
                                        let state = state.clone();
                                        move |_ev, _window, cx| {
                                            let _ = state.borrow_mut().confirm_exit_discard();
                                            cx.quit();
                                        }
                                    },
                                ))
                                .child(compact_tool_button(
                                    "exit-cancel",
                                    "キャンセル",
                                    &tokens,
                                    false,
                                    {
                                        let state = state.clone();
                                        let weak = weak.clone();
                                        move |_ev, _window, cx| {
                                            state.borrow_mut().cancel_exit();
                                            let _ = weak.update(cx, |_, cx| cx.notify());
                                        }
                                    },
                                )),
                        ),
                )
            })
            .child(div().flex_1().min_h(px(0.0)).child(self.dock_area.clone()))
            // フッター（28px、A Quiet Console）。
            .child(
                div()
                    .h(px(dimensions::FOOTER_HEIGHT))
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(tokens.spacing_md))
                    .px(px(tokens.spacing_lg))
                    .bg(rgb(tokens.background))
                    .border_t_1()
                    .border_color(rgb(tokens.border))
                    .font(ui_font())
                    .text_size(px(tokens.font_size_sm))
                    .text_color(rgb(tokens.text_muted))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(tokens.spacing_md))
                            .min_w(px(0.0))
                            .child(
                                div()
                                    .font(ui_font_weight(500.0))
                                    .text_color(rgb(tokens.text))
                                    .overflow_hidden()
                                    .child(project_name),
                            )
                            .child("104.0 BPM")
                            .child("4/4")
                            .child("48,000 Hz"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(tokens.spacing_md))
                            .flex_none()
                            .child("Space 再生 · Ctrl+Z 元に戻す · Ctrl+Shift+Z やり直し")
                            .child(
                                div()
                                    .h(px(18.0))
                                    .px(px(6.0))
                                    .flex()
                                    .items_center()
                                    .rounded(px(tokens.radius))
                                    .border_1()
                                    .border_color(rgb(tokens.border))
                                    .font(mono_font())
                                    .text_size(px(tokens.font_size_sm))
                                    .text_color(rgb(tokens.text_muted))
                                    .child(match profile {
                                        Some(ProfileId::Daw) => "DAW",
                                        Some(ProfileId::Score) => "Score",
                                        Some(ProfileId::Retro) => "DAW",
                                        None => "DAW",
                                    }),
                            ),
                    ),
            )
    }
}

fn separator_vertical(tokens: &ThemeTokens) -> gpui::Div {
    div()
        .w(px(1.0))
        .h(px(tokens.spacing_lg))
        .bg(rgb(tokens.border))
}

#[cfg(test)]
mod t42_tests {
    use super::*;

    #[test]
    fn score_menu_closes_on_escape_or_outside_click_only_when_open() {
        assert!(score_menu_should_close(true, Some("escape"), false));
        assert!(score_menu_should_close(true, None, true));
        assert!(!score_menu_should_close(false, Some("escape"), false));
        assert!(!score_menu_should_close(true, Some("enter"), false));
    }

    #[test]
    fn empty_lane_placeholder_handles_piano_roll_and_other_tracks() {
        assert!(
            empty_lane_placeholder("Piano Roll", false)
                .unwrap()
                .contains("ピアノロール")
        );
        assert!(empty_lane_placeholder("ボーカル", true).is_none());
        assert!(
            empty_lane_placeholder("Drums", false)
                .unwrap()
                .contains("リージョン")
        );
    }

    #[test]
    fn busy_progress_fraction_maps_busy_to_progress_bar_value() {
        assert_eq!(busy_progress_fraction(false), None);
        assert_eq!(busy_progress_fraction(true), Some(0.45));
    }

    #[test]
    fn vst3_program_and_preset_come_before_parameter_list() {
        let pos = |name: &str| {
            PLUGIN_SECTION_ORDER
                .iter()
                .position(|s| *s == name)
                .unwrap()
        };
        assert!(pos("program") < pos("parameter"));
        assert!(pos("preset") < pos("parameter"));
        assert!(pos("chain") < pos("program"));
    }

    #[test]
    fn parameter_title_is_not_hard_truncated_for_ellipsis() {
        let long = "MIDI/controller/very-long-parameter-name-that-should-be-ellipsized";
        assert_eq!(parameter_title_for_display(long), long);
    }
}
