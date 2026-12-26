//! GPUI シェル（DockArea + パネル）。
//!
//! レイアウトは `kss-container-api` のマニフェスト（パネル寄与）が
//! 駆動する: アクティブなプロファイルのパネルだけが構築され、
//! 不要なコンテナのパネルは作られない。

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext as _, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, canvas, div, fill, point,
    prelude::FluentBuilder as _, px, rgb, size,
};
use gpui_component::WindowExt as _;
use gpui_component::dock::{
    BasePanel, DockArea, DockLayout, DockPlacement, DockSkin, Panel, PanelEvent, panel_handle,
};
use gpui_component::input::{Input, InputEvent, InputState};
use kss_container_api::{PanelSlot, ProfileId};
use kss_container_daw::{PianoRollViewport, layout_notes, layout_timeline};
use kss_container_score::{
    KeyModifiers, ScoreCanvasData, lyric_input_value, new_lyric_input, paint_score_canvas,
};
use kss_score_model::{Accidental, NoteType, Step};
use kss_ui::{TextKind, ThemeTokens, badge, panel_header, text_label, tool_button};

use crate::ShellState;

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
        div().w_full().h(px(220.0)).child(canvas(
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
        ))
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
            .bg(rgb(tokens.background))
            .child(panel_header("音声編集", &tokens, None))
            .child(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(self.waveform(&tokens))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_2()
                            .child(tool_button(
                                "audio-play",
                                "再生",
                                &tokens,
                                false,
                                command_click!(state, weak, "transport.play"),
                            ))
                            .child(tool_button(
                                "audio-stop",
                                "停止",
                                &tokens,
                                false,
                                command_click!(state, weak, "transport.stop"),
                            ))
                            .child(tool_button(
                                "audio-undo",
                                "元に戻す",
                                &tokens,
                                false,
                                command_click!(state, weak, "audio.undo"),
                            ))
                            .child(tool_button(
                                "audio-redo",
                                "やり直し",
                                &tokens,
                                false,
                                command_click!(state, weak, "audio.redo"),
                            ))
                            .child(tool_button(
                                "audio-trim",
                                "末尾トリム",
                                &tokens,
                                false,
                                command_click!(state, weak, "audio.trim_end"),
                            ))
                            .child(tool_button(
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
                    .px_4()
                    .pb_2()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .child(tool_button(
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
                    .child(tool_button(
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
                    .child(tool_button(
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
                                .map(|_| format!(
                                    "プロジェクトを保存しました: {}",
                                    p.display()
                                ))
                        ),
                    ))
                    .child(tool_button(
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
                    .px_4()
                    .child(text_label(status, &tokens, TextKind::Muted)),
            )
            .child(div().px_4().child(text_label(
                if self.message.borrow().is_empty() {
                    "波形は選択リージョンのピーク表示。再生はエンジンのバッファ再生で位置が進みます。"
                        .to_string()
                } else {
                    self.message.borrow().clone()
                },
                &tokens,
                TextKind::Muted,
            )))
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
        let (tokens, lines) = {
            let guard = self.state.borrow();
            let tokens = ThemeTokens::for_theme(guard.theme());
            let transport = guard.host().transport();
            let selection = guard.host().selection();
            let mut lines = vec![
                format!("再生位置: {} samples", transport.position.get()),
                format!("再生中: {}", transport.playing),
            ];
            if let Some(kind) = guard.audio_output_kind() {
                lines.push(format!("音声出力: {}", kind.label()));
            }
            if let Some(range) = selection.range {
                lines.push(format!(
                    "選択: {}..{} samples",
                    range.0.get(),
                    range.1.get()
                ));
            }
            if let Some(audio) = guard.audio_state() {
                if let Some(p) = audio.selected_region_params() {
                    lines.push(format!("開始: {} samples", p.start_sample));
                    lines.push(format!("オフセット: {} samples", p.offset_samples));
                    lines.push(format!("長さ: {} samples", p.length_samples));
                    lines.push(format!(
                        "フェード: {} / {} samples",
                        p.fade_in_samples, p.fade_out_samples
                    ));
                }
                lines.push(format!(
                    "Undo可: {} / Redo可: {}",
                    audio.can_undo(),
                    audio.can_redo()
                ));
                if let Some(err) = audio.last_error() {
                    lines.push(format!("エラー: {err}"));
                }
            }
            (tokens, lines)
        };
        let weak = cx.weak_entity();
        let state = self.state.clone();
        let mut body = div().flex().flex_col().gap_2().p_4();
        for line in lines {
            body = body.child(text_label(line, &tokens, TextKind::Body));
        }
        div()
            .id("audio-inspector-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(tokens.background))
            .child(panel_header("リージョン", &tokens, None))
            .child(body)
            .child(
                div()
                    .px_4()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(tool_button(
                        "insp-trim",
                        "末尾トリム",
                        &tokens,
                        false,
                        command_click!(state, weak, "audio.trim_end"),
                    ))
                    .child(tool_button(
                        "insp-fade",
                        "フェード100ms",
                        &tokens,
                        false,
                        command_click!(state, weak, "audio.apply_fade"),
                    )),
            )
            .child(div().px_4().pt_2().child(text_label(
                "トリム／フェードはコマンド経由で適用され、Undo できます。",
                &tokens,
                TextKind::Muted,
            )))
    }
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
        let (data, lines, parts_snapshot) = {
            let guard = self.state.borrow();
            let data = guard.score_state().map(ScoreCanvasData::from_state);
            let mut lines = Vec::new();
            let mut parts_snapshot: Vec<(kss_score_model::PartId, String, String, u32, bool)> =
                Vec::new();
            if let Some(score) = guard.score_state() {
                lines.push(format!(
                    "音符 {} / 小節 {} / 選択 {}（{}件）",
                    score.score().note_count(),
                    score.score().measure_count(),
                    score
                        .selected_note()
                        .map(|id| id.as_u64().to_string())
                        .unwrap_or_else(|| "なし".into()),
                    score.selected_notes().len()
                ));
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
                let (nt, dots) = score.input_duration();
                let active_part = score
                    .active_part()
                    .and_then(|id| score.score().part(id))
                    .map(|p| format!("{} ({} スタッフ)", p.name(), p.staff_count()))
                    .unwrap_or_else(|| "なし".into());
                lines.push(format!(
                    "パート {} / 入力対象 {} / アクティブパート {}",
                    score.score().part_count(),
                    score
                        .active_part()
                        .map(|id| id.as_u64().to_string())
                        .unwrap_or_else(|| "なし".into()),
                    active_part
                ));
                lines.push(format!(
                    "入力 {:?}{} / 休符 {} / スタッフ {} / カーソル tick {} / 音符入力モード {}",
                    nt,
                    if dots > 0 { "." } else { "" },
                    score.input_is_rest(),
                    score.active_staff(),
                    score.cursor_tick(),
                    if score.note_input_mode() { "ON" } else { "OFF" }
                ));
                let cursor = score.playback_cursor();
                lines.push(format!(
                    "再生 sample {} / tick {} / ページ {} 段 {} x {:.1}",
                    score.playback_sample().get(),
                    score.playback_tick(),
                    cursor.page,
                    cursor.system,
                    cursor.x
                ));
                lines.push(format!(
                    "表示ページ {}/{} / scroll {:.0},{:.0} / zoom {:.2} / コピー {}",
                    score.view().page + 1,
                    score.layout().pages.len().max(1),
                    score.view().scroll_x,
                    score.view().scroll_y,
                    score.view().zoom,
                    if score.has_clipboard() {
                        "あり"
                    } else {
                        "なし"
                    }
                ));
                lines.push(format!(
                    "Undo可 {} / Redo可 {}",
                    score.can_undo(),
                    score.can_redo()
                ));
                if let Some(lyric) = score.lyric_input() {
                    lines.push(format!(
                        "歌詞IME 確定:{} 未確定:{}",
                        lyric.committed, lyric.composition
                    ));
                }
                if let Some(err) = score.last_error() {
                    lines.push(format!("エラー: {err}"));
                }
                for w in score.import_warning_lines() {
                    lines.push(w);
                }
            }
            (data, lines, parts_snapshot)
        };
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
        let input = Input::new(&self.lyric_input).w(px(240.0));
        let row = |children: Vec<gpui::Stateful<gpui::Div>>| {
            let mut r = div().flex().flex_row().flex_wrap().items_center().gap_2();
            for c in children {
                r = r.child(c);
            }
            r
        };
        let row1 = row(vec![
            tool_button(
                "score-new",
                "新規(4小節)",
                &tokens,
                false,
                score_click!(state, weak, |score| score.reset_new_score()),
            ),
            tool_button(
                "score-new8",
                "新規8小節",
                &tokens,
                false,
                score_click!(state, weak, |score| score.reset_new_score_with_measures(8)),
            ),
            tool_button(
                "score-new16",
                "新規16小節",
                &tokens,
                false,
                score_click!(state, weak, |score| score.reset_new_score_with_measures(16)),
            ),
            tool_button(
                "score-add-note",
                "音符追加",
                &tokens,
                false,
                score_click!(state, weak, |score| score.insert_at_cursor()),
            ),
            tool_button(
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
            ),
            tool_button(
                "score-delete",
                "削除",
                &tokens,
                false,
                score_click!(state, weak, |score| score.delete_selected()),
            ),
            tool_button(
                "score-prev",
                "選択←",
                &tokens,
                false,
                score_click!(state, weak, |score| score.select_step(-1)),
            ),
            tool_button(
                "score-next",
                "選択→",
                &tokens,
                false,
                score_click!(state, weak, |score| score.select_step(1)),
            ),
            tool_button(
                "score-undo",
                "元に戻す",
                &tokens,
                false,
                score_click!(state, weak, |score| score.undo()),
            ),
            tool_button(
                "score-redo",
                "やり直し",
                &tokens,
                false,
                score_click!(state, weak, |score| score.redo()),
            ),
        ]);
        let row2 = row(vec![
            tool_button(
                "dur-whole",
                "全",
                &tokens,
                false,
                score_click!(state, weak, |score| score
                    .set_input_duration(NoteType::Whole, 0)),
            ),
            tool_button(
                "dur-half",
                "2分",
                &tokens,
                false,
                score_click!(state, weak, |score| score
                    .set_input_duration(NoteType::Half, 0)),
            ),
            tool_button(
                "dur-quarter",
                "4分",
                &tokens,
                true,
                score_click!(state, weak, |score| score
                    .set_input_duration(NoteType::Quarter, 0)),
            ),
            tool_button(
                "dur-eighth",
                "8分",
                &tokens,
                false,
                score_click!(state, weak, |score| score
                    .set_input_duration(NoteType::Eighth, 0)),
            ),
            tool_button(
                "dur-sixteenth",
                "16分",
                &tokens,
                false,
                score_click!(state, weak, |score| score
                    .set_input_duration(NoteType::Sixteenth, 0)),
            ),
            tool_button(
                "part-add",
                "パート追加",
                &tokens,
                false,
                command_click!(state, weak, "score.add_part"),
            ),
            tool_button(
                "part-remove",
                "パート削除",
                &tokens,
                false,
                command_click!(state, weak, "score.remove_part"),
            ),
            tool_button(
                "part-next",
                "次パート",
                &tokens,
                false,
                command_click!(state, weak, "score.next_part"),
            ),
            tool_button(
                "staff-1",
                "上段",
                &tokens,
                false,
                score_click!(state, weak, |score| score.set_active_staff(1)),
            ),
            tool_button(
                "staff-2",
                "下段",
                &tokens,
                false,
                score_click!(state, weak, |score| score.set_active_staff(2)),
            ),
            tool_button(
                "rest-toggle",
                "休符切替",
                &tokens,
                false,
                score_click!(state, weak, |score| {
                    let next = !score.input_is_rest();
                    score.set_input_rest(next);
                }),
            ),
        ]);
        let row3 = row(vec![
            tool_button(
                "pitch-c4",
                "C4",
                &tokens,
                false,
                score_click!(state, weak, |score| score.insert_pitch(Step::C, 4, None)),
            ),
            tool_button(
                "pitch-d4",
                "D4",
                &tokens,
                false,
                score_click!(state, weak, |score| score.insert_pitch(Step::D, 4, None)),
            ),
            tool_button(
                "pitch-e4",
                "E4",
                &tokens,
                false,
                score_click!(state, weak, |score| score.insert_pitch(Step::E, 4, None)),
            ),
            tool_button(
                "pitch-f4",
                "F4",
                &tokens,
                false,
                score_click!(state, weak, |score| score.insert_pitch(Step::F, 4, None)),
            ),
            tool_button(
                "pitch-g4",
                "G4",
                &tokens,
                false,
                score_click!(state, weak, |score| score.insert_pitch(Step::G, 4, None)),
            ),
            tool_button(
                "pitch-a4",
                "A4",
                &tokens,
                false,
                score_click!(state, weak, |score| score.insert_pitch(Step::A, 4, None)),
            ),
            tool_button(
                "pitch-b4",
                "B4",
                &tokens,
                false,
                score_click!(state, weak, |score| score.insert_pitch(Step::B, 4, None)),
            ),
            tool_button(
                "pitch-fs4",
                "F#4",
                &tokens,
                false,
                score_click!(state, weak, |score| score.insert_pitch(
                    Step::F,
                    4,
                    Some(Accidental::Sharp)
                )),
            ),
        ]);
        let row4 = row(vec![
            tool_button(
                "lyric-begin",
                "歌詞入力開始",
                &tokens,
                false,
                score_click!(state, weak, |score| score.begin_lyric_input(None)),
            ),
            tool_button(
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
            ),
            tool_button(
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
            ),
            tool_button(
                "score-project-save",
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
            ),
            tool_button(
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
            ),
        ]);
        let row5 = row(vec![
            tool_button(
                "score-prev-page",
                "前ページ",
                &tokens,
                false,
                score_click!(state, weak, |score| score.prev_page()),
            ),
            tool_button(
                "score-next-page",
                "次ページ",
                &tokens,
                false,
                score_click!(state, weak, |score| score.next_page()),
            ),
            tool_button(
                "score-follow",
                "再生追従",
                &tokens,
                false,
                score_click!(state, weak, |score| score.follow_playback_cursor()),
            ),
            tool_button(
                "score-add-measure",
                "小節追加",
                &tokens,
                false,
                score_click!(state, weak, |score| score.add_measure()),
            ),
            tool_button(
                "score-remove-measure",
                "小節削除",
                &tokens,
                false,
                score_click!(state, weak, |score| score.remove_selected_measure()),
            ),
            tool_button(
                "score-copy",
                "コピー",
                &tokens,
                false,
                score_click!(state, weak, |score| score.copy_selected()),
            ),
            tool_button(
                "score-paste",
                "貼付け",
                &tokens,
                false,
                score_click!(state, weak, |score| score.paste_at_cursor()),
            ),
            tool_button(
                "score-nudge-left",
                "←移動",
                &tokens,
                false,
                score_click!(state, weak, |score| {
                    score.nudge_selected_offset(-(kss_core::PPQ / 4))
                }),
            ),
            tool_button(
                "score-nudge-right",
                "→移動",
                &tokens,
                false,
                score_click!(state, weak, |score| {
                    score.nudge_selected_offset(kss_core::PPQ / 4)
                }),
            ),
            tool_button(
                "score-zoom-in",
                "拡大",
                &tokens,
                false,
                score_click!(state, weak, |score| score.zoom_view_by(1.25)),
            ),
            tool_button(
                "score-zoom-out",
                "縮小",
                &tokens,
                false,
                score_click!(state, weak, |score| score.zoom_view_by(0.8)),
            ),
        ]);
        let note_input_on = self
            .state
            .borrow()
            .score_state()
            .map(|s| s.note_input_mode())
            .unwrap_or(false);
        let row6 = row(vec![
            tool_button(
                "score-note-input-mode",
                if note_input_on {
                    "音符入力 ON"
                } else {
                    "音符入力 OFF"
                },
                &tokens,
                note_input_on,
                score_click!(state, weak, |score| score.toggle_note_input_mode()),
            ),
            tool_button(
                "score-toggle-dot",
                "付点切替",
                &tokens,
                false,
                score_click!(state, weak, |score| {
                    let (t, d) = score.input_duration();
                    score.set_input_duration(t, if d == 0 { 1 } else { 0 })
                }),
            ),
            tool_button(
                "score-toggle-tie",
                "タイ",
                &tokens,
                false,
                score_click!(state, weak, |score| score.toggle_tie_selected()),
            ),
            tool_button(
                "score-toggle-slur",
                "スラー",
                &tokens,
                false,
                score_click!(state, weak, |score| score.toggle_slur_selected()),
            ),
            tool_button(
                "score-pitch-up",
                "音高↑",
                &tokens,
                false,
                score_click!(state, weak, |score| score.nudge_selected_pitch_steps(1)),
            ),
            tool_button(
                "score-pitch-down",
                "音高↓",
                &tokens,
                false,
                score_click!(state, weak, |score| score.nudge_selected_pitch_steps(-1)),
            ),
            tool_button(
                "score-part-up",
                "パート上へ",
                &tokens,
                false,
                command_click!(state, weak, "score.move_part_up"),
            ),
            tool_button(
                "score-part-down",
                "パート下へ",
                &tokens,
                false,
                command_click!(state, weak, "score.move_part_down"),
            ),
        ]);
        // パート一覧（クリックで選択し、名前・略称欄へ反映する）。
        let mut part_rows = div().flex().flex_col().gap_1();
        for (idx, (pid, pname, pabbr, nstaff, is_active)) in parts_snapshot.iter().enumerate() {
            let pid = *pid;
            let pname_cl = pname.clone();
            let pabbr_cl = pabbr.clone();
            let label = if pabbr.is_empty() {
                format!("{}. {}（{} スタッフ）", idx + 1, pname, nstaff)
            } else {
                format!("{}. {} / {}（{} スタッフ）", idx + 1, pname, pabbr, nstaff)
            };
            let bg = if *is_active {
                tokens.accent
            } else {
                tokens.surface
            };
            let fg = if *is_active {
                tokens.background
            } else {
                tokens.text
            };
            let st = state.clone();
            let wk = weak.clone();
            let name_in = self.part_name_input.clone();
            let abbr_in = self.part_abbr_input.clone();
            part_rows = part_rows.child(
                div()
                    .id(("score-part-row", idx))
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .rounded(px(tokens.radius))
                    .bg(rgb(bg))
                    .text_size(px(tokens.font_size_sm))
                    .text_color(rgb(fg))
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
                    .child(label),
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
        let part_name_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(Input::new(&self.part_name_input).w(px(160.0)))
            .child(Input::new(&self.part_abbr_input).w(px(120.0)))
            .child(tool_button(
                "score-apply-part-name",
                "名前適用",
                &tokens,
                false,
                apply_part_name,
            ));
        let mut body = div().px_4().py_2().flex().flex_col().gap_1();
        for line in lines {
            body = body.child(text_label(line, &tokens, TextKind::Body));
        }
        if !message.is_empty() {
            body = body.child(text_label(message, &tokens, TextKind::Muted));
        }
        div()
            .id("score-view-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(tokens.background))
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
                move |event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut App| {
                    // テキスト入力（歌詞 IME・パート名欄等）にフォーカス中はキーボード音符入力をしない。
                    if window.has_focused_input(cx) {
                        return;
                    }
                    let ks = &event.keystroke;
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
            .child(panel_header("譜面", &tokens, None))
            .child(
                div()
                    .px_4()
                    .py_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(row1)
                    .child(row2)
                    .child(row3)
                    .child(row4)
                    .child(row5)
                    .child(row6)
                    .child(part_rows)
                    .child(part_name_row)
                    .child(div().flex().flex_row().items_center().gap_2().child(input)),
            )
            .child(body)
            .child(
                div()
                    .flex_1()
                    .min_h(px(280.0))
                    .on_mouse_down(gpui::MouseButton::Left, {
                        let state = state.clone();
                        let weak = weak.clone();
                        let bounds = self.canvas_bounds.clone();
                        let dragging = self.dragging.clone();
                        let rect_drag = self.rect_drag.clone();
                        move |event: &gpui::MouseDownEvent, _window: &mut Window, cx: &mut App| {
                            let wx = (event.position.x / px(1.0)) as f64;
                            let wy = (event.position.y / px(1.0)) as f64;
                            if let Some((x, y)) = score_page_point(&state, &bounds, wx, wy) {
                                let extend = event.modifiers.shift;
                                let hit = {
                                    let mut guard = state.borrow_mut();
                                    guard
                                        .score_state_mut()
                                        .and_then(|s| {
                                            s.select_at_page_point_extended(x, y, extend).ok()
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
                        move |event: &gpui::MouseMoveEvent, _window: &mut Window, cx: &mut App| {
                            if !event.dragging() {
                                return;
                            }
                            let wx = (event.position.x / px(1.0)) as f64;
                            let wy = (event.position.y / px(1.0)) as f64;
                            // 矩形選択中は矩形内の音符を選択する。
                            if let Some((sx, sy)) = *rect_drag.borrow() {
                                if let Some((x, y)) = score_page_point(&state, &bounds, wx, wy) {
                                    let mut guard = state.borrow_mut();
                                    if let Some(score) = guard.score_state_mut() {
                                        score.select_notes_in_page_rect(sx, sy, x, y);
                                    }
                                }
                                let _ = weak.update(cx, |_, cx| cx.notify());
                                return;
                            }
                            if !*dragging.borrow() {
                                return;
                            }
                            if let Some((x, y)) = score_page_point(&state, &bounds, wx, wy) {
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
                        move |_: &gpui::MouseUpEvent, _: &mut Window, _: &mut App| {
                            *dragging.borrow_mut() = false;
                            *rect_drag.borrow_mut() = None;
                        }
                    })
                    .on_mouse_up_out(gpui::MouseButton::Left, {
                        let dragging = self.dragging.clone();
                        let rect_drag = self.rect_drag.clone();
                        move |_: &gpui::MouseUpEvent, _: &mut Window, _: &mut App| {
                            *dragging.borrow_mut() = false;
                            *rect_drag.borrow_mut() = None;
                        }
                    })
                    .on_scroll({
                        let state = state.clone();
                        let weak = weak.clone();
                        move |event: &gpui::ScrollEvent, _window: &mut Window, cx: &mut App| {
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
                    .child(score_canvas),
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
        "retro-view" => PanelKind::RetroView,
        "daw-keyboard" | "retro-keyboard" => PanelKind::ScreenKeyboard,
        _ => PanelKind::Placeholder,
    }
}

const TIMELINE_ROW_HEIGHT: f64 = 48.0;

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
        let (tokens, tracks, regions, end_sample, playhead) = {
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
            (
                tokens,
                tracks,
                regions,
                end_sample,
                transport.position.get(),
            )
        };
        let row_count = tracks.len().max(1);
        let total_height = TIMELINE_ROW_HEIGHT * row_count as f64;
        let total_samples = end_sample.max(1);
        let playhead_frac = (playhead.max(0) as f64 / total_samples as f64).clamp(0.0, 1.0) as f32;
        let muted_ids: Vec<kss_core::TrackId> =
            tracks.iter().filter(|t| t.muted).map(|t| t.id).collect();
        let rects = layout_timeline(&tracks, &regions, total_samples, 1.0);
        let region_rows: Vec<(f64, f64, usize, bool, bool)> = rects
            .iter()
            .filter_map(|rect| {
                let row = tracks.iter().position(|t| t.id == rect.track_id)?;
                let reg = regions.iter().find(|r| r.id == rect.id)?;
                Some((
                    rect.x,
                    rect.width,
                    row,
                    reg.selected,
                    muted_ids.contains(&rect.track_id),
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
                let row_h = bounds.size.height / row_count.max(1) as f32;
                for row in 0..row_count {
                    let y = bounds.top() + row_h * row as f32;
                    window.paint_quad(fill(
                        Bounds {
                            origin: point(bounds.left(), y + row_h - px(1.0)),
                            size: size(bounds.size.width, px(1.0)),
                        },
                        rgb(tokens.border),
                    ));
                    if row % 2 == 1 {
                        window.paint_quad(fill(
                            Bounds {
                                origin: point(bounds.left(), y),
                                size: size(bounds.size.width, row_h - px(1.0)),
                            },
                            rgb(tokens.surface),
                        ));
                    }
                }
                for i in 1..4 {
                    let x = bounds.left() + bounds.size.width * (i as f32 / 4.0);
                    window.paint_quad(fill(
                        Bounds {
                            origin: point(x, bounds.top()),
                            size: size(px(1.0), bounds.size.height),
                        },
                        rgb(tokens.border),
                    ));
                }
                for (rx, rw, row, selected, muted) in rows {
                    let x = bounds.left() + bounds.size.width * rx as f32;
                    let w = (bounds.size.width * rw as f32).max(px(2.0));
                    let y = bounds.top() + row_h * row as f32 + px(3.0);
                    let h = (row_h - px(6.0)).max(px(6.0));
                    let color = if selected {
                        tokens.accent
                    } else if muted {
                        tokens.text_muted
                    } else {
                        tokens.playhead
                    };
                    window.paint_quad(fill(
                        Bounds {
                            origin: point(x, y),
                            size: size(w, h),
                        },
                        rgb(color),
                    ));
                }
                let px_x = bounds.left() + bounds.size.width * playhead_frac;
                window.paint_quad(fill(
                    Bounds {
                        origin: point(px_x, bounds.top()),
                        size: size(px(2.0), bounds.size.height),
                    },
                    rgb(tokens.accent),
                ));
            },
        );

        let mut track_rows = div().w(px(150.0)).flex().flex_col().flex_none();
        for (idx, track) in tracks.iter().enumerate() {
            let track_id = track.id;
            let name = track.name.clone();
            let muted = track.muted;
            let solo = track.solo;
            let sel = track.selected;
            let state_for_click = state.clone();
            let weak_for_click = weak.clone();
            let msg_for_click = message.clone();
            let bg = if sel { tokens.accent } else { tokens.surface };
            let fg = if sel { tokens.background } else { tokens.text };
            let mut flags = String::new();
            if muted {
                flags.push_str(" [M]");
            }
            if solo {
                flags.push_str(" [S]");
            }
            let name_click = name.clone();
            let row = div()
                .id(("timeline-track-row", idx))
                .cursor_pointer()
                .h(px(TIMELINE_ROW_HEIGHT as f32))
                .px_2()
                .flex()
                .items_center()
                .justify_between()
                .bg(rgb(bg))
                .border_b_1()
                .border_color(rgb(tokens.border))
                .text_size(px(tokens.font_size_sm))
                .text_color(rgb(fg))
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
                .child(format!("{name}{flags}"));
            track_rows = track_rows.child(row);
        }
        if tracks.is_empty() {
            track_rows = track_rows.child(
                div()
                    .h(px(TIMELINE_ROW_HEIGHT as f32))
                    .px_2()
                    .flex()
                    .items_center()
                    .child(text_label("トラックなし", &tokens, TextKind::Muted)),
            );
        }

        let canvas_area = div()
            .id("daw-timeline-canvas-area")
            .flex_1()
            .h(px(total_height as f32))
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
                    let row = (((wy - by) / (bh / row_count as f64)).floor() as usize)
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
            .child(timeline_canvas);

        let (selected_track, selected_region, undo_ok, redo_ok, err) = {
            let guard = self.state.borrow();
            if let Some(daw) = guard.daw_state() {
                (
                    daw.selected_track().map(|id| id.as_u64()),
                    daw.selected_region().map(|id| id.as_u64()),
                    daw.can_undo(),
                    daw.can_redo(),
                    daw.last_error().map(str::to_string),
                )
            } else {
                (
                    None,
                    None,
                    false,
                    false,
                    Some("DAW コンテナ未初期化".into()),
                )
            }
        };

        let row = |children: Vec<gpui::Stateful<gpui::Div>>| {
            let mut r = div().flex().flex_row().flex_wrap().items_center().gap_2();
            for c in children {
                r = r.child(c);
            }
            r
        };
        let toolbar1 = row(vec![
            tool_button(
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
            ),
            tool_button(
                "tl-add-track",
                "トラック追加",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "daw.add_track"),
            ),
            tool_button(
                "tl-delete-track",
                "トラック削除",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "daw.delete_track"),
            ),
            tool_button(
                "tl-split",
                "リージョン分割",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "daw.split_region"),
            ),
            tool_button(
                "tl-delete-region",
                "リージョン削除",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "daw.delete_region"),
            ),
            tool_button(
                "tl-trim-end",
                "末尾トリム",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "daw.trim_region_end"),
            ),
        ]);
        let toolbar2 = row(vec![
            tool_button(
                "tl-play",
                "再生",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "transport.play"),
            ),
            tool_button(
                "tl-stop",
                "停止",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "transport.stop"),
            ),
            tool_button(
                "tl-undo",
                "元に戻す",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "daw.undo"),
            ),
            tool_button(
                "tl-redo",
                "やり直し",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "daw.redo"),
            ),
            tool_button(
                "tl-nudge-left",
                "←移動",
                &tokens,
                false,
                daw_action_click!(state.clone(), weak.clone(), self.message, |daw| {
                    let id = daw.selected_region().ok_or("no region selected")?;
                    daw.nudge_region(id, -1_000)?;
                    Ok("リージョンを左へ移動".into())
                }),
            ),
            tool_button(
                "tl-nudge-right",
                "→移動",
                &tokens,
                false,
                daw_action_click!(state.clone(), weak.clone(), self.message, |daw| {
                    let id = daw.selected_region().ok_or("no region selected")?;
                    daw.nudge_region(id, 1_000)?;
                    Ok("リージョンを右へ移動".into())
                }),
            ),
        ]);
        let toolbar3 = row(vec![
            tool_button(
                "tl-save-project",
                "プロジェクト保存",
                &tokens,
                false,
                save_file_click!(
                    state.clone(),
                    weak.clone(),
                    self.message.clone(),
                    "untitled.kssproj",
                    |s: &mut ShellState, p: &std::path::Path| s
                        .save_project_file(p)
                        .map(|_| format!("プロジェクトを保存しました: {}", p.display()))
                ),
            ),
            tool_button(
                "tl-open-project",
                "プロジェクトを開く",
                &tokens,
                false,
                open_file_click!(
                    state.clone(),
                    weak.clone(),
                    self.message.clone(),
                    "プロジェクトファイルを開く",
                    |s: &mut ShellState, p: &std::path::Path| s
                        .load_project_file(p)
                        .map(|r| r.summary())
                ),
            ),
            tool_button(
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
            ),
        ]);

        let mut body = div().px_4().py_2().flex().flex_col().gap_1();
        body = body.child(text_label(
            format!(
                "トラック {} / リージョン {} / 再生位置 {} / 終端 {} / 選択トラック {:?} / 選択リージョン {:?} / Undo {} Redo {}",
                tracks.len(),
                regions.len(),
                playhead,
                end_sample,
                selected_track,
                selected_region,
                undo_ok,
                redo_ok
            ),
            &tokens,
            TextKind::Body,
        ));
        if let Some(e) = err {
            body = body.child(text_label(format!("エラー: {e}"), &tokens, TextKind::Muted));
        }
        let msg = self.message.borrow().clone();
        if !msg.is_empty() {
            body = body.child(text_label(msg, &tokens, TextKind::Muted));
        }

        div()
            .id("daw-timeline-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(tokens.background))
            .child(panel_header("タイムライン", &tokens, None))
            .child(
                div()
                    .px_4()
                    .py_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(toolbar1)
                    .child(toolbar2)
                    .child(toolbar3),
            )
            .child(body)
            .child(
                div()
                    .px_4()
                    .pb_2()
                    .flex()
                    .flex_row()
                    .child(track_rows)
                    .child(canvas_area),
            )
            .child(div().px_4().pb_2().child(text_label(
                "クリックで選択、リージョンをドラッグで移動、右端ドラッグで末尾トリム。編集はすべて Undo/Redo できます。",
                &tokens,
                TextKind::Muted,
            )))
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
        let (tokens, tracks, master_gain) = {
            let guard = self.state.borrow();
            let tokens = ThemeTokens::for_theme(guard.theme());
            let (tracks, master) = match guard.daw_state() {
                Some(daw) => (daw.timeline_tracks(), daw.master_gain_db()),
                None => (Vec::new(), 0.0),
            };
            (tokens, tracks, master)
        };
        let weak = cx.weak_entity();
        let state = self.state.clone();
        let message = self.message.clone();

        let mut track_list = div().flex().flex_col().gap_1();
        for (idx, track) in tracks.iter().enumerate() {
            let track_id = track.id;
            let name = track.name.clone();
            let gain = track.gain_db;
            let pan = track.pan;
            let flags = format!(
                "{}{}",
                if track.muted { " [M]" } else { "" },
                if track.solo { " [S]" } else { "" }
            );
            let selected = track.selected;
            let state_click = state.clone();
            let weak_click = weak.clone();
            let msg_click = message.clone();
            let input_click = self.name_input.clone();
            let name_for_input = name.clone();
            let name_click = name.clone();
            let bg = if selected {
                tokens.accent
            } else {
                tokens.surface
            };
            let fg = if selected {
                tokens.background
            } else {
                tokens.text
            };
            let row = div()
                .id(("mixer-track-row", idx))
                .cursor_pointer()
                .px_2()
                .py_1()
                .rounded(px(tokens.radius))
                .bg(rgb(bg))
                .text_size(px(tokens.font_size_sm))
                .text_color(rgb(fg))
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
                .child(format!("{name}{flags}  {gain:+.1} dB  pan {pan:+.1}"));
            track_list = track_list.child(row);
        }
        if tracks.is_empty() {
            track_list = track_list.child(text_label("トラックなし", &tokens, TextKind::Muted));
        }

        let row = |children: Vec<gpui::Stateful<gpui::Div>>| {
            let mut r = div().flex().flex_row().flex_wrap().items_center().gap_2();
            for c in children {
                r = r.child(c);
            }
            r
        };
        let track_controls = row(vec![
            tool_button(
                "mix-add-track",
                "トラック追加",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "daw.add_track"),
            ),
            tool_button(
                "mix-delete-track",
                "トラック削除",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "daw.delete_track"),
            ),
            tool_button(
                "mix-mute",
                "ミュート切替",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "daw.toggle_mute"),
            ),
            tool_button(
                "mix-solo",
                "ソロ切替",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "daw.toggle_solo"),
            ),
        ]);
        let gain_controls = row(vec![
            tool_button(
                "mix-gain-down",
                "音量 -1dB",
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
            tool_button(
                "mix-gain-up",
                "音量 +1dB",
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
            tool_button(
                "mix-pan-left",
                "パン 左",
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
            tool_button(
                "mix-pan-right",
                "パン 右",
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
            tool_button(
                "mix-pan-center",
                "パン 中央",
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
        ]);
        let master_controls = row(vec![
            tool_button(
                "mix-master-down",
                "マスター -1dB",
                &tokens,
                false,
                daw_action_click!(state.clone(), weak.clone(), self.message, |daw| {
                    let next = (daw.master_gain_db() - 1.0).max(-96.0);
                    daw.set_master_gain(next)?;
                    Ok(format!("マスター: {next:.1} dB"))
                }),
            ),
            tool_button(
                "mix-master-up",
                "マスター +1dB",
                &tokens,
                false,
                daw_action_click!(state.clone(), weak.clone(), self.message, |daw| {
                    let next = (daw.master_gain_db() + 1.0).min(24.0);
                    daw.set_master_gain(next)?;
                    Ok(format!("マスター: {next:.1} dB"))
                }),
            ),
            tool_button(
                "mix-master-reset",
                "マスター 0dB",
                &tokens,
                false,
                daw_action_click!(state.clone(), weak.clone(), self.message, |daw| {
                    daw.set_master_gain(0.0)?;
                    Ok("マスター: 0.0 dB".into())
                }),
            ),
            tool_button(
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
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(Input::new(&self.name_input).w(px(200.0)))
            .child(tool_button(
                "mix-apply-name",
                "名前適用",
                &tokens,
                false,
                apply_name,
            ));

        let msg = self.message.borrow().clone();
        div()
            .id("daw-mixer-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(tokens.background))
            .child(panel_header("ミキサー", &tokens, None))
            .child(
                div()
                    .px_4()
                    .py_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(text_label(
                        format!("マスターバス: {master_gain:+.1} dB"),
                        &tokens,
                        TextKind::Body,
                    ))
                    .child(track_list)
                    .child(input_element)
                    .child(track_controls)
                    .child(gain_controls)
                    .child(master_controls),
            )
            .child(div().px_4().child(text_label(
                if msg.is_empty() {
                    "各トラックの音量/パン/ミュート/ソロとマスターバス。変更は Undo/Redo 対象です。"
                        .to_string()
                } else {
                    msg
                },
                &tokens,
                TextKind::Muted,
            )))
    }
}

const PIANO_ROLL_MIN_PITCH: u8 = 36;
const PIANO_ROLL_MAX_PITCH: u8 = 84;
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
        let (tokens, lines, rects, selected_note, max_tick) = {
            let guard = self.state.borrow();
            let tokens = ThemeTokens::for_theme(guard.theme());
            let mut lines = Vec::new();
            let mut rects = Vec::new();
            let mut selected_note = None;
            let mut max_tick = 1_920_i64;
            if let Some(daw) = guard.daw_state() {
                let notes = daw.notes();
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
            (tokens, lines, rects, selected_note, max_tick)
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
        let mut body = div().px_4().py_2().flex().flex_col().gap_1();
        for line in lines {
            body = body.child(text_label(line, &tokens, TextKind::Body));
        }
        let buttons = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap_2()
            .child(tool_button(
                "daw-add-note",
                "ノート追加",
                &tokens,
                false,
                command_click!(state, weak, "daw.add_note"),
            ))
            .child(tool_button(
                "daw-delete-note",
                "ノート削除",
                &tokens,
                false,
                command_click!(state, weak, "daw.delete_note"),
            ))
            .child(tool_button(
                "daw-undo",
                "元に戻す",
                &tokens,
                false,
                command_click!(state, weak, "daw.undo"),
            ))
            .child(tool_button(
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
            .child(panel_header("ピアノロール", &tokens, None))
            .child(div().px_4().pt_2().child(buttons))
            .child(body)
            .child(div().flex_1().min_h(px(300.0)).child(piano_canvas))
            .child(div().px_4().pb_2().child(text_label(
                "ノートは DAW コマンド経由で編集され、Undo/Redo できます。",
                &tokens,
                TextKind::Muted,
            )))
    }
}

/// プラグインラックパネル（Inspector）。
pub struct DawPluginRackPanel {
    state: SharedState,
    message: Rc<RefCell<String>>,
    focus_handle: FocusHandle,
}

impl DawPluginRackPanel {
    fn new(state: SharedState, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            state,
            message: Rc::new(RefCell::new(String::new())),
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (tokens, lines) = {
            let guard = self.state.borrow();
            let tokens = ThemeTokens::for_theme(guard.theme());
            let mut lines = Vec::new();
            if let Some(daw) = guard.daw_state() {
                let chain = daw.plugin_chain();
                lines.push(format!("プラグイン: {} 件", chain.len()));
                for &id in chain {
                    let desc = daw
                        .plugin_host()
                        .descriptor(id)
                        .map(|d| format!("{} [{}]", d.name, d.format))
                        .unwrap_or_else(|| "不明".into());
                    let latency = daw
                        .plugin_host()
                        .latency_samples(id)
                        .map(|v| v.to_string())
                        .unwrap_or_else(|_| "-".into());
                    lines.push(format!("  {id}: {desc} / latency {latency} samples"));
                }
                match daw.latency_summary() {
                    Ok(summary) => lines.push(format!(
                        "合計レイテンシ: {} samples / PDC 対象 {} 件",
                        summary.total_latency_samples,
                        summary.plugins.len()
                    )),
                    Err(e) => lines.push(format!("レイテンシ取得失敗: {e}")),
                }
                match daw.sfz_path() {
                    Some(path) => lines.push(format!("SFZ 音源: {}", path.display())),
                    None => lines
                        .push("SFZ 音源: 未指定（ノート再生には .sfz の設定が必要です）".into()),
                }
                if let Some(err) = daw.last_error() {
                    lines.push(format!("エラー: {err}"));
                }
            } else {
                lines.push("DAW コンテナ未初期化".into());
            }
            lines.push(format!(
                "保存済みプラグイン状態: {} 件",
                guard.daw_saved_plugin_states()
            ));
            (tokens, lines)
        };
        let weak = cx.weak_entity();
        let state = self.state.clone();
        let mut body = div().px_4().py_2().flex().flex_col().gap_1();
        for line in lines {
            body = body.child(text_label(line, &tokens, TextKind::Body));
        }
        let buttons = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap_2()
            .child(tool_button(
                "daw-insert-plugin",
                "プラグイン挿入",
                &tokens,
                false,
                command_click!(state, weak, "daw.insert_plugin"),
            ))
            .child(tool_button(
                "daw-save-plugin-state",
                "状態保存",
                &tokens,
                false,
                command_click!(state, weak, "daw.save_plugin_state"),
            ))
            .child(tool_button(
                "daw-recover-plugin",
                "復旧",
                &tokens,
                false,
                command_click!(state, weak, "daw.recover_plugin"),
            ))
            .child(tool_button(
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
            .child(tool_button(
                "daw-clear-sfz",
                "SFZ解除",
                &tokens,
                false,
                command_click!(state, weak, "daw.clear_sfz"),
            ));
        let message = self.message.borrow().clone();
        div()
            .id("daw-plugin-rack-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(tokens.background))
            .child(panel_header("プラグイン", &tokens, None))
            .child(body)
            .child(div().px_4().pb_2().child(buttons))
            .child(if message.is_empty() {
                div().px_4().child(text_label(
                    "CLAP 優先の隔離ホスト。SFZ 再生は外部 sfizz_render 経由です。",
                    &tokens,
                    TextKind::Muted,
                ))
            } else {
                div()
                    .px_4()
                    .pb_2()
                    .child(text_label(message, &tokens, TextKind::Muted))
            })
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
        let (tokens, lines, enabled) = {
            let guard = self.state.borrow();
            let tokens = ThemeTokens::for_theme(guard.theme());
            let mut lines = Vec::new();
            let mut enabled = false;
            if let Some(daw) = guard.daw_state() {
                match daw.bit_reduction() {
                    Some(params) => {
                        enabled = true;
                        lines.push("状態: ON".to_string());
                        lines.push(format!("ビット深度: {} bit", params.bit_depth));
                        lines.push(format!(
                            "サンプルレート: {} Hz → {} Hz（1/{:.0} 相当）",
                            daw.sample_rate(),
                            params.target_sample_rate,
                            daw.sample_rate() as f64 / params.target_sample_rate.max(1) as f64
                        ));
                    }
                    None => lines.push("状態: OFF".to_string()),
                }
                if let Some(err) = daw.last_error() {
                    lines.push(format!("エラー: {err}"));
                }
            } else {
                lines.push("DAW コンテナ未初期化".into());
            }
            (tokens, lines, enabled)
        };
        let weak = cx.weak_entity();
        let state = self.state.clone();
        let mut body = div().px_4().py_2().flex().flex_col().gap_1();
        for line in lines {
            body = body.child(text_label(line, &tokens, TextKind::Body));
        }
        div()
            .id("daw-bit-reduction-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(tokens.background))
            .child(panel_header("ビット低減", &tokens, None))
            .child(body)
            .child(div().px_4().pb_2().child(tool_button(
                "daw-toggle-bit-reduction",
                if enabled {
                    "ビット低減 OFF"
                } else {
                    "ビット低減 ON"
                },
                &tokens,
                enabled,
                command_click!(state, weak, "daw.toggle_bit_reduction"),
            )))
            .child(div().px_4().child(text_label(
                "ビット深度量子化＋サンプル＆ホールドによるサンプルレート低減。",
                &tokens,
                TextKind::Muted,
            )))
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (tokens, keys, pressed, midi_status) = {
            let guard = self.state.borrow();
            let kb = guard.keyboard();
            (
                ThemeTokens::for_theme(guard.theme()),
                kb.keys(),
                kb.pressed().to_vec(),
                guard.midi_input_status().to_string(),
            )
        };
        let weak = cx.weak_entity();
        let mut row = div()
            .flex()
            .flex_row()
            .items_start()
            .px(px(tokens.spacing_md))
            .gap_1();
        for key in &keys {
            let note = key.note;
            let is_pressed = pressed.contains(&note);
            let bg = if is_pressed {
                tokens.accent
            } else if key.black {
                tokens.background
            } else {
                tokens.surface
            };
            let fg = if is_pressed {
                tokens.background
            } else if key.black {
                tokens.text
            } else {
                tokens.text_muted
            };
            let press_state = self.state.clone();
            let press_weak = weak.clone();
            let release_state = self.state.clone();
            let release_weak = weak.clone();
            let release_out_state = self.state.clone();
            let release_out_weak = weak.clone();
            let key_div = div()
                .flex_1()
                .h(px(if key.black { 64.0 } else { 104.0 }))
                .bg(rgb(bg))
                .border_1()
                .border_color(rgb(tokens.border))
                .flex()
                .flex_col()
                .items_center()
                .justify_end()
                .pb_1()
                .cursor_pointer()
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
                .child(
                    div()
                        .text_size(px(tokens.font_size_sm))
                        .text_color(rgb(fg))
                        .child(crate::keyboard::note_name(note)),
                );
            row = row.child(key_div);
        }
        let pressed_label = if pressed.is_empty() {
            "（押下なし）クリック／タップで試聴".to_string()
        } else {
            pressed
                .iter()
                .map(|n| crate::keyboard::note_name(*n))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let state = self.state.clone();
        let weak2 = weak.clone();
        div()
            .id("screen-keyboard-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(tokens.background))
            .child(panel_header("画面鍵盤", &tokens, None))
            .child(row)
            .child(
                div()
                    .px(px(tokens.spacing_md))
                    .py(px(tokens.spacing_xs))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(text_label(pressed_label, &tokens, TextKind::Body))
                    .child(text_label(midi_status, &tokens, TextKind::Muted))
                    .child(tool_button(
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
        Some("Retro".into())
    }
    fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        "Retro"
    }
}

impl Render for RetroViewPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (
            tokens,
            lines,
            rects,
            selected_note,
            max_tick,
            bit_on,
            pattern_steps,
            pattern_selected,
        ) = {
            let guard = self.state.borrow();
            let tokens = ThemeTokens::for_theme(guard.theme());
            let mut lines = Vec::new();
            let mut rects = Vec::new();
            let mut selected_note = None;
            let mut max_tick = 1_920_i64;
            let mut bit_on = false;
            let mut pattern_steps: [(bool, u8, u8); 16] = [(false, 60, 100); 16];
            let mut pattern_selected = 0usize;
            if let Some(retro) = guard.retro_state() {
                let pattern = retro.pattern();
                for (i, step) in pattern.steps().iter().enumerate() {
                    pattern_steps[i] = (step.on, step.note, step.velocity);
                }
                pattern_selected = retro.pattern_selected_step();
                lines.push(format!(
                    "パターン: ON {} ステップ / 選択 {} ({} BPM)",
                    pattern.active_count(),
                    pattern_selected + 1,
                    pattern.bpm() as i64
                ));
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
                    retro.can_undo(),
                    retro.can_redo()
                ));
                match retro.sfz_path() {
                    Some(path) => lines.push(format!("SFZ 音源: {}", path.display())),
                    None => lines
                        .push("SFZ 音源: 未指定（ノート再生には .sfz の設定が必要です）".into()),
                }
                match retro.bit_reduction() {
                    Some(p) => {
                        bit_on = true;
                        lines.push(format!(
                            "ビット低減: ON ({} bit / {} Hz)",
                            p.bit_depth, p.target_sample_rate
                        ));
                    }
                    None => lines.push("ビット低減: OFF".into()),
                }
                if let Some(err) = retro.last_error() {
                    lines.push(format!("エラー: {err}"));
                }
            } else {
                lines.push("Retro コンテナ未初期化".into());
            }
            (
                tokens,
                lines,
                rects,
                selected_note,
                max_tick,
                bit_on,
                pattern_steps,
                pattern_selected,
            )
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
        let mut body = div().px_4().py_2().flex().flex_col().gap_1();
        for line in lines {
            body = body.child(text_label(line, &tokens, TextKind::Body));
        }
        let buttons = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap_2()
            .child(tool_button(
                "retro-add-note",
                "ノート追加",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.add_note"),
            ))
            .child(tool_button(
                "retro-delete-note",
                "ノート削除",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.delete_note"),
            ))
            .child(tool_button(
                "retro-undo",
                "元に戻す",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.undo"),
            ))
            .child(tool_button(
                "retro-redo",
                "やり直し",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.redo"),
            ))
            .child(tool_button(
                "retro-play",
                "再生",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "transport.play"),
            ))
            .child(tool_button(
                "retro-stop",
                "停止",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "transport.stop"),
            ))
            .child(tool_button(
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
            .child(tool_button(
                "retro-clear-sfz",
                "SFZ解除",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.clear_sfz"),
            ))
            .child(tool_button(
                "retro-toggle-bit-reduction",
                if bit_on {
                    "ビット低減 OFF"
                } else {
                    "ビット低減 ON"
                },
                &tokens,
                bit_on,
                command_click!(state.clone(), weak.clone(), "retro.toggle_bit_reduction"),
            ));
        // 16 ステップグリッド（クリックで ON/OFF＋選択。ノート/ベロシティは
        // 選択ステップに対して下段ボタンで編集する）。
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
        let mut pattern_grid = div().flex().flex_row().flex_wrap().gap_1();
        for (index, (on, note, velocity)) in pattern_steps.iter().enumerate() {
            let cmd = format!("retro.pattern_toggle.{index}");
            let st = state.clone();
            let wk = weak.clone();
            let label = if *on {
                format!("{}:{}:{velocity}", index + 1, note)
            } else {
                format!("{}", index + 1)
            };
            pattern_grid = pattern_grid.child(tool_button(
                STEP_IDS[index],
                label,
                &tokens,
                *on || pattern_selected == index,
                move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                    let _ = st.borrow_mut().execute_command(&cmd);
                    let _ = wk.update(cx, |_, cx| cx.notify());
                },
            ));
        }
        let pattern_buttons = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap_2()
            .child(tool_button(
                "retro-pattern-clear",
                "パターンクリア",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.pattern_clear"),
            ))
            .child(tool_button(
                "retro-pattern-undo",
                "パターンUndo",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.pattern_undo"),
            ))
            .child(tool_button(
                "retro-pattern-redo",
                "パターンRedo",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.pattern_redo"),
            ))
            .child(tool_button(
                "retro-pattern-note-down",
                "音高-",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.pattern_note_down"),
            ))
            .child(tool_button(
                "retro-pattern-note-up",
                "音高+",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.pattern_note_up"),
            ))
            .child(tool_button(
                "retro-pattern-velocity-down",
                "Vel-",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.pattern_velocity_down"),
            ))
            .child(tool_button(
                "retro-pattern-velocity-up",
                "Vel+",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.pattern_velocity_up"),
            ))
            .child(tool_button(
                "retro-pattern-preview",
                "パターン試聴(SFZ)",
                &tokens,
                false,
                command_click!(state.clone(), weak.clone(), "retro.pattern_preview"),
            ));
        let message = self.message.borrow().clone();
        div()
            .id("retro-view-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(tokens.background))
            .child(panel_header("Retro", &tokens, None))
            .child(div().px_4().pt_2().child(buttons))
            .child(div().px_4().pt_1().child(pattern_grid))
            .child(div().px_4().pt_1().child(pattern_buttons))
            .child(body)
            .child(div().flex_1().min_h(px(280.0)).child(piano_canvas))
            .child(div().px_4().pb_2().child(text_label(
                if message.is_empty() {
                    "ピアノロール MIDI＋16ステップパターン＋SFZ 音源（CLAP ワーカー優先、sfizz_render フォールバック）＋ビット低減。ノート/パターン再生には SFZ の設定が必要です。"
                        .to_string()
                } else {
                    message
                },
                &tokens,
                TextKind::Muted,
            )))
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
            .child(panel_header(self.title_text, &tokens, None))
            .child(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(text_label(self.body.clone(), &tokens, TextKind::Body))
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
                let allow = state.borrow_mut().should_allow_window_close();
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
        let contributions: Vec<_> = self.state.borrow().host().panels_for_active_profile();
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
                .child(inspector, Some(px(300.0)))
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
            });
        }
        self.panel_weaks = weaks;
    }

    fn switch_profile(&mut self, profile: ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.borrow_mut().activate_profile(profile).is_err() {
            return;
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (tokens, profile, position, playing, initialized, assets, exit_pending, unsaved_hint) = {
            let guard = self.state.borrow();
            (
                ThemeTokens::for_theme(guard.theme()),
                guard.profile(),
                guard.host().transport().position.get(),
                guard.host().transport().playing,
                guard.initialized_ids(),
                guard.loaded_assets(),
                guard.exit_confirmation_pending(),
                guard.has_unsaved_hint(),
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
            tool_button(
                id,
                label,
                &tokens,
                current == Some(p),
                move |_ev, window, cx| {
                    let _ = weak.update(cx, |shell, cx| shell.switch_profile(p, window, cx));
                },
            )
        };
        let play_state = state.clone();
        let play_weak_shell = weak.clone();
        div()
            .id("kss-shell")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(tokens.background))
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
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px(px(tokens.spacing_md))
                    .py(px(tokens.spacing_sm))
                    .bg(rgb(tokens.surface))
                    .border_b_1()
                    .border_color(rgb(tokens.border))
                    .child(text_label("Kernel Sound Studio", &tokens, TextKind::Title))
                    .child(separator_vertical(&tokens))
                    .child(profile_button("profile-daw", "DAW", ProfileId::Daw, weak.clone(), tokens, profile))
                    .child(profile_button("profile-score", "Score", ProfileId::Score, weak.clone(), tokens, profile))
                    .child(profile_button("profile-retro", "Retro", ProfileId::Retro, weak.clone(), tokens, profile))
                    .child(separator_vertical(&tokens))
                    .child(tool_button("shell-play", if playing { "再生中…" } else { "再生" }, &tokens, playing, {
                        let weak = weak.clone();
                        move |_ev, _window, cx| {
                            let _ = weak.update(cx, |shell, cx| shell.run_command("transport.play", cx));
                        }
                    }))
                    .child(tool_button("shell-stop", "停止", &tokens, false, {
                        let weak = weak.clone();
                        move |_ev, _window, cx| {
                            let _ = weak.update(cx, |shell, cx| shell.run_command("transport.stop", cx));
                        }
                    }))
                    .child(tool_button("shell-undo", "元に戻す", &tokens, false, {
                        let weak = weak.clone();
                        move |_ev, _window, cx| {
                            let _ = weak.update(cx, |shell, cx| shell.run_command("audio.undo", cx));
                        }
                    }))
                    .child(tool_button("shell-redo", "やり直し", &tokens, false, {
                        let weak = weak.clone();
                        move |_ev, _window, cx| {
                            let _ = weak.update(cx, |shell, cx| shell.run_command("audio.redo", cx));
                        }
                    }))
                    .child(badge(format!("位置 {position} samples"), &tokens))
                    .child(badge(
                        format!(
                            "初期化済み: {}",
                            initialized.iter().map(|c| c.as_str()).collect::<Vec<_>>().join(", ")
                        ),
                        &tokens,
                    ))
                    .child(badge(
                        format!("資産: {}", if assets.is_empty() { "なし".into() } else { assets.join(", ") }),
                        &tokens,
                    ))
                    .child(badge(
                        if unsaved_hint { "未保存の変更あり" } else { "保存済み" },
                        &tokens,
                    ))
                    .child(tool_button("shell-exit", "終了", &tokens, false, {
                        let state = state.clone();
                        let weak = weak.clone();
                        move |_ev, _window, cx| {
                            if state.borrow_mut().request_exit() {
                                cx.quit();
                            } else {
                                let _ = weak.update(cx, |_, cx| cx.notify());
                            }
                        }
                    })),
            )
            .when(exit_pending, |this| {
                this.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px(px(tokens.spacing_md))
                        .py(px(tokens.spacing_sm))
                        .bg(rgb(tokens.surface_alt))
                        .child(text_label("未保存の変更があります。終了しますか？", &tokens, TextKind::Body))
                        .child(tool_button("exit-save", "保存して終了", &tokens, false, {
                            let state = state.clone();
                            move |_ev, _window, cx| {
                                let path = state.borrow().project_path().map(|p| p.to_path_buf());
                                match path {
                                    Some(p) => {
                                        if state.borrow_mut().save_project_file(&p).is_ok() {
                                            cx.quit();
                                        }
                                    }
                                    None => {
                                        let rx = cx.prompt_for_new_path(&dialog_dir(), Some("untitled.kssproj"));
                                        let st = state.clone();
                                        cx.spawn(async move |cx| {
                                            if let Ok(Ok(Some(p))) = rx.await
                                                && st.borrow_mut().save_project_file(&p).is_ok()
                                            {
                                                cx.update(|cx| cx.quit());
                                            }
                                        })
                                        .detach();
                                    }
                                }
                            }
                        }))
                        .child(tool_button("exit-discard", "保存せず終了", &tokens, false, {
                            let state = state.clone();
                            move |_ev, _window, cx| {
                                let _ = state.borrow_mut().confirm_exit_discard();
                                cx.quit();
                            }
                        }))
                        .child(tool_button("exit-cancel", "キャンセル", &tokens, false, {
                            let state = state.clone();
                            let weak = weak.clone();
                            move |_ev, _window, cx| {
                                state.borrow_mut().cancel_exit();
                                let _ = weak.update(cx, |_, cx| cx.notify());
                            }
                        })),
                )
            })
            .child(div().flex_1().child(self.dock_area.clone()))
            .child(div().px_4().py_2().child(text_label(format!(
                "プロファイル: {}（マニフェスト駆動・遅延初期化） / Space: 再生 / Ctrl+Z: Undo / Ctrl+Shift+Z: Redo",
                profile.map(|p| p.as_str()).unwrap_or("<none>")
            ), &tokens, TextKind::Muted)))
    }
}

fn separator_vertical(tokens: &ThemeTokens) -> gpui::Div {
    div()
        .w(px(1.0))
        .h(px(tokens.spacing_lg))
        .bg(rgb(tokens.border))
}
