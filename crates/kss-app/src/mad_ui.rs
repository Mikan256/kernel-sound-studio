//! 音MAD パネル（Center）。
//!
//! `ShellState` の MAD API（取込・自動スライス・編集・Undo/Redo・試聴・WAV 書出）を
//! まとめて操作する。音声のみを扱い、動画・映像 UI は持たない。
//! 描画は `ThemeTokens` のみを参照し、アニメーションは `Warp` の reduced-motion を尊重する。

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, App, AppContext as _, Bounds, Context, Div, Entity, EventEmitter,
    FocusHandle, Focusable, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Stateful, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, canvas, div, fill,
    point, prelude::FluentBuilder as _, px, relative, rgb, size,
};
use gpui_component::dock::{BasePanel, Panel, PanelEvent};
use gpui_component::input::{Input, InputEvent, InputState};
use kss_container_daw::mad::{
    MAD_DEFAULT_VELOCITY, MAD_GAIN_DB_MAX, MAD_GAIN_DB_MIN, MAD_PITCH_MAX, MAD_PITCH_MIN,
    MAD_STRETCH_MAX, MAD_STRETCH_MIN, MAD_VELOCITY_MAX, MAD_VELOCITY_MIN,
};
use kss_container_daw::{
    MadPeak, MadSlice, MadSliceUpdate, MadState, MadStepUpdate, SliceId,
};

const MAD_PADS: usize = 8;
const MAD_PATTERN_STEPS: usize = 16;
use kss_core::MediaId;
use kss_ui::{
    IconKind, TextKind, ThemeTokens, badge, compact_icon_tool_button, compact_tool_button,
    compact_tool_button_dyn, empty_state, error_card, mix_color, mono_font, text_label, ui_font,
    ui_font_weight,
};

use crate::ui::{RedoEdit, SharedState, UndoEdit};

const PAD_IDS: [&str; MAD_PADS] = [
    "mad-pad-0",
    "mad-pad-1",
    "mad-pad-2",
    "mad-pad-3",
    "mad-pad-4",
    "mad-pad-5",
    "mad-pad-6",
    "mad-pad-7",
];

const STEP_IDS: [&str; MAD_PATTERN_STEPS] = [
    "mad-step-0",
    "mad-step-1",
    "mad-step-2",
    "mad-step-3",
    "mad-step-4",
    "mad-step-5",
    "mad-step-6",
    "mad-step-7",
    "mad-step-8",
    "mad-step-9",
    "mad-step-10",
    "mad-step-11",
    "mad-step-12",
    "mad-step-13",
    "mad-step-14",
    "mad-step-15",
];

type PeaksCache = Rc<RefCell<Option<(MediaId, usize, Vec<MadPeak>)>>>;
type WaveformBounds = Rc<RefCell<Option<(f64, f64, f64, f64)>>>;

/// スライスリストとインスペクタへ渡す選択中メディアの表示情報。
struct MadEditorMedia {
    media_id: Option<MediaId>,
    frames: u64,
    rate: Option<u32>,
    name: Option<String>,
    peaks: Vec<MadPeak>,
}

const WAVEFORM_COLUMNS: usize = 192;
const WAVEFORM_HEIGHT: f32 = 126.0;

/// 数値入力欄の対象。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MadInputField {
    Bpm,
    Pitch,
    Stretch,
    Gain,
    Start,
    End,
    FadeIn,
    FadeOut,
    StepPitch,
    StepVelocity,
}

/// スライス開始・終了フレームの範囲サマリ（例: `1200..4800`）。
pub(crate) fn slice_range_label(slice: &MadSlice) -> String {
    format!("{}..{}", slice.start, slice.end)
}

/// スライスの適用パラメータ要約（一覧行用）。
pub(crate) fn slice_params_summary(slice: &MadSlice) -> String {
    let mut parts = Vec::new();
    if slice.pitch != 0 {
        parts.push(format!("P{:+#}", slice.pitch));
    }
    if (slice.stretch - 1.0).abs() > 1e-9 {
        parts.push(format!("S{:.2}x", slice.stretch));
    }
    if slice.reverse {
        parts.push("Rev".to_string());
    }
    if slice.gain_db.abs() > 1e-6 {
        parts.push(format!("{:.1}dB", slice.gain_db));
    }
    if slice.fade_in > 0 || slice.fade_out > 0 {
        parts.push(format!("F{}/{}", slice.fade_in, slice.fade_out));
    }
    if slice.normalize {
        parts.push("Norm".to_string());
    }
    if parts.is_empty() {
        "既定".to_string()
    } else {
        parts.join(" · ")
    }
}

/// 波形上のフレーム位置に含まれるスライスを返す。
/// 重なる場合は範囲が最も狭いものを優先する。
pub(crate) fn find_slice_at_frame(
    slices: &[MadSlice],
    media_id: MediaId,
    frame: u64,
) -> Option<SliceId> {
    slices
        .iter()
        .filter(|slice| slice.media_id == media_id && slice.start <= frame && frame < slice.end)
        .min_by_key(|slice| slice.end.saturating_sub(slice.start))
        .map(|slice| slice.id.clone())
}

/// 分割位置を決める。波形クリック位置がスライス内ならその位置、そうでなければ中央。
pub(crate) fn split_point_for(slice: &MadSlice, clicked: Option<u64>) -> u64 {
    match clicked {
        Some(frame) if slice.start < frame && frame < slice.end => frame,
        _ => slice.start + (slice.end - slice.start).max(1) / 2,
    }
}

/// 半音ピッチ入力（-24..=24）。
pub(crate) fn parse_pitch(raw: &str) -> Result<i8, String> {
    let value: i8 = raw
        .trim()
        .parse()
        .map_err(|_| format!("ピッチは整数で指定してください（例: 0）: {raw}"))?;
    if !(MAD_PITCH_MIN..=MAD_PITCH_MAX).contains(&value) {
        return Err(format!(
            "ピッチは {MAD_PITCH_MIN}..={MAD_PITCH_MAX} 半音の範囲で指定してください: {value}"
        ));
    }
    Ok(value)
}

/// タイムストレッチ倍率入力（0.25..=4.0）。
pub(crate) fn parse_stretch(raw: &str) -> Result<f64, String> {
    let value: f64 = raw
        .trim()
        .parse()
        .map_err(|_| format!("ストレッチは数値で指定してください（例: 1.0）: {raw}"))?;
    if !value.is_finite() || !(MAD_STRETCH_MIN..=MAD_STRETCH_MAX).contains(&value) {
        return Err(format!(
            "ストレッチは {MAD_STRETCH_MIN}..={MAD_STRETCH_MAX} の範囲で指定してください: {raw}"
        ));
    }
    Ok(value)
}

/// ゲイン入力（-60.0..=24.0 dB）。
pub(crate) fn parse_gain(raw: &str) -> Result<f32, String> {
    let value: f32 = raw
        .trim()
        .parse()
        .map_err(|_| format!("ゲインは数値で指定してください（例: 0.0）: {raw}"))?;
    if !value.is_finite() || !(MAD_GAIN_DB_MIN..=MAD_GAIN_DB_MAX).contains(&value) {
        return Err(format!(
            "ゲインは {MAD_GAIN_DB_MIN}..={MAD_GAIN_DB_MAX} dB の範囲で指定してください: {raw}"
        ));
    }
    Ok(value)
}

/// 非負フレーム数入力。
pub(crate) fn parse_frame(raw: &str) -> Result<u64, String> {
    raw.trim()
        .parse::<u64>()
        .map_err(|_| format!("フレームは 0 以上の整数で指定してください: {raw}"))
}

/// BPM 入力（20.0..=400.0）。
pub(crate) fn parse_bpm(raw: &str) -> Result<f64, String> {
    let value: f64 = raw
        .trim()
        .parse()
        .map_err(|_| format!("BPM は数値で指定してください（例: 120.0）: {raw}"))?;
    if !value.is_finite() || !(20.0..=400.0).contains(&value) {
        return Err(format!("BPM は 20.0..=400.0 の範囲で指定してください: {raw}"));
    }
    Ok(value)
}

/// パターンのベロシティ入力（1..=127）。
pub(crate) fn parse_velocity(raw: &str) -> Result<u8, String> {
    let value: u8 = raw
        .trim()
        .parse()
        .map_err(|_| format!("ベロシティは整数で指定してください（例: 100）: {raw}"))?;
    if !(MAD_VELOCITY_MIN..=MAD_VELOCITY_MAX).contains(&value) {
        return Err(format!(
            "ベロシティは {MAD_VELOCITY_MIN}..={MAD_VELOCITY_MAX} の範囲で指定してください: {value}"
        ));
    }
    Ok(value)
}

/// WAV 書出ループ回数（空欄は既定 1、1..=64）。
pub(crate) fn parse_export_loops(raw: &str) -> Result<u32, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(1);
    }
    let value: u32 = trimmed
        .parse()
        .map_err(|_| format!("ループ回数は整数で指定してください（既定 1）: {raw}"))?;
    if !(1..=64).contains(&value) {
        return Err(format!("ループ回数は 1..=64 の範囲で指定してください: {value}"));
    }
    Ok(value)
}

/// reduced-motion では 0、通常は small 遷移時間を返す。
pub(crate) fn motion_duration(tokens: &ThemeTokens, reduce_motion: bool) -> Duration {
    if reduce_motion {
        Duration::ZERO
    } else {
        tokens.motion.duration_small
    }
}

/// 操作結果をメッセージ／エラー欄へ振り分ける。
pub(crate) fn record_outcome(
    message: &Rc<RefCell<String>>,
    error: &Rc<RefCell<String>>,
    outcome: Result<String, String>,
) {
    match outcome {
        Ok(label) => {
            *message.borrow_mut() = label;
            error.borrow_mut().clear();
        }
        Err(err) => {
            message.borrow_mut().clear();
            *error.borrow_mut() = err;
        }
    }
}

fn format_f64_value(value: f64) -> String {
    if (value - value.round()).abs() < 1e-9 {
        format!("{value:.1}")
    } else {
        format!("{value:.2}")
    }
}

fn selected_slice_id(mad: &MadState) -> Option<SliceId> {
    mad.selected_slice
        .clone()
        .or_else(|| mad.slices.first().map(|slice| slice.id.clone()))
}

fn slice_name<'a>(slices: &'a [MadSlice], id: &'a SliceId) -> &'a str {
    slices
        .iter()
        .find(|slice| &slice.id == id)
        .map(|slice| slice.name.as_str())
        .unwrap_or(id.as_str())
}

fn dialog_dir() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// 音MAD パネル（Center）。
pub struct MadPanel {
    state: SharedState,
    message: Rc<RefCell<String>>,
    error: Rc<RefCell<String>>,
    focus_handle: FocusHandle,
    bpm_input: Entity<InputState>,
    loops_input: Entity<InputState>,
    pitch_input: Entity<InputState>,
    stretch_input: Entity<InputState>,
    gain_input: Entity<InputState>,
    start_input: Entity<InputState>,
    end_input: Entity<InputState>,
    fade_in_input: Entity<InputState>,
    fade_out_input: Entity<InputState>,
    step_pitch_input: Entity<InputState>,
    step_velocity_input: Entity<InputState>,
    /// 入力欄の最終同期キー（編集状態が変わった時だけ再同期する）。
    inputs_synced: Rc<RefCell<String>>,
    /// 選択中メディアの波形ピークキャッシュ。
    peaks_cache: PeaksCache,
    /// 波形 Canvas の直近描画領域（x, y, w, h）。
    waveform_bounds: WaveformBounds,
    /// 波形描画中の元メディア。
    waveform_media: Rc<Cell<Option<MediaId>>>,
    /// 波形描画中の元メディア総フレーム数。
    waveform_frames: Rc<Cell<u64>>,
    /// 最後に波形クリックしたフレーム（スライス分割位置）。
    split_cursor: Rc<Cell<Option<u64>>>,
    ffmpeg_path: Option<PathBuf>,
}

impl MadPanel {
    /// 音MAD パネルを作る。
    pub fn new(state: SharedState, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let bpm_input = cx.new(|cx| InputState::new(window, cx).placeholder("120.0"));
        let loops_input = cx.new(|cx| InputState::new(window, cx).placeholder("1"));
        loops_input.update(cx, |input, cx| input.set_value("1", window, cx));
        let pitch_input = cx.new(|cx| InputState::new(window, cx).placeholder("0"));
        let stretch_input = cx.new(|cx| InputState::new(window, cx).placeholder("1.0"));
        let gain_input = cx.new(|cx| InputState::new(window, cx).placeholder("0.0"));
        let start_input = cx.new(|cx| InputState::new(window, cx).placeholder("0"));
        let end_input = cx.new(|cx| InputState::new(window, cx).placeholder("0"));
        let fade_in_input = cx.new(|cx| InputState::new(window, cx).placeholder("0"));
        let fade_out_input = cx.new(|cx| InputState::new(window, cx).placeholder("0"));
        let step_pitch_input = cx.new(|cx| InputState::new(window, cx).placeholder("0"));
        let step_velocity_input = cx.new(|cx| InputState::new(window, cx).placeholder("100"));

        macro_rules! bind_commit {
            ($input:ident, $field:expr) => {
                cx.subscribe_in(&$input, window, move |this, input, event, _window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        let raw = input.read(cx).value().trim().to_string();
                        let outcome = this.commit_field($field, &raw);
                        record_outcome(&this.message, &this.error, outcome);
                        cx.notify();
                    }
                })
                .detach();
            };
        }
        bind_commit!(bpm_input, MadInputField::Bpm);
        bind_commit!(pitch_input, MadInputField::Pitch);
        bind_commit!(stretch_input, MadInputField::Stretch);
        bind_commit!(gain_input, MadInputField::Gain);
        bind_commit!(start_input, MadInputField::Start);
        bind_commit!(end_input, MadInputField::End);
        bind_commit!(fade_in_input, MadInputField::FadeIn);
        bind_commit!(fade_out_input, MadInputField::FadeOut);
        bind_commit!(step_pitch_input, MadInputField::StepPitch);
        bind_commit!(step_velocity_input, MadInputField::StepVelocity);

        Self {
            state,
            message: Rc::new(RefCell::new(String::new())),
            error: Rc::new(RefCell::new(String::new())),
            focus_handle: cx.focus_handle(),
            bpm_input,
            loops_input,
            pitch_input,
            stretch_input,
            gain_input,
            start_input,
            end_input,
            fade_in_input,
            fade_out_input,
            step_pitch_input,
            step_velocity_input,
            inputs_synced: Rc::new(RefCell::new(String::new())),
            peaks_cache: Rc::new(RefCell::new(None)),
            waveform_bounds: Rc::new(RefCell::new(None)),
            waveform_media: Rc::new(Cell::new(None)),
            waveform_frames: Rc::new(Cell::new(0)),
            split_cursor: Rc::new(Cell::new(None)),
            ffmpeg_path: kss_engine::resolve_ffmpeg(),
        }
    }

    /// 入力欄の確定（Enter / Blur）を現在の MAD 状態へ反映する。
    fn commit_field(&self, field: MadInputField, raw: &str) -> Result<String, String> {
        match field {
            MadInputField::Bpm => {
                let bpm = parse_bpm(raw)?;
                self.state.borrow_mut().mad_set_bpm(bpm)?;
                Ok(format!("BPM を {bpm:.1} に設定しました"))
            }
            MadInputField::Pitch
            | MadInputField::Stretch
            | MadInputField::Gain
            | MadInputField::Start
            | MadInputField::End
            | MadInputField::FadeIn
            | MadInputField::FadeOut => {
                let slice_id = {
                    let guard = self.state.borrow();
                    let mad = guard
                        .mad_state()
                        .ok_or_else(|| "音MAD 状態がありません".to_string())?;
                    selected_slice_id(mad)
                        .ok_or_else(|| "編集するスライスを選択してください".to_string())?
                };
                let update = match field {
                    MadInputField::Pitch => MadSliceUpdate {
                        pitch: Some(parse_pitch(raw)?),
                        ..Default::default()
                    },
                    MadInputField::Stretch => MadSliceUpdate {
                        stretch: Some(parse_stretch(raw)?),
                        ..Default::default()
                    },
                    MadInputField::Gain => MadSliceUpdate {
                        gain_db: Some(parse_gain(raw)?),
                        ..Default::default()
                    },
                    MadInputField::Start => MadSliceUpdate {
                        start: Some(parse_frame(raw)?),
                        ..Default::default()
                    },
                    MadInputField::End => MadSliceUpdate {
                        end: Some(parse_frame(raw)?),
                        ..Default::default()
                    },
                    MadInputField::FadeIn => MadSliceUpdate {
                        fade_in: Some(parse_frame(raw)?),
                        ..Default::default()
                    },
                    MadInputField::FadeOut => MadSliceUpdate {
                        fade_out: Some(parse_frame(raw)?),
                        ..Default::default()
                    },
                    _ => unreachable!(),
                };
                self.state.borrow_mut().mad_update_slice(&slice_id, update)?;
                Ok(format!("スライス {slice_id} を更新しました"))
            }
            MadInputField::StepPitch => {
                let pitch = parse_pitch(raw)?;
                let step = {
                    let guard = self.state.borrow();
                    guard
                        .mad_state()
                        .map(|mad| mad.pattern.selected_step)
                        .ok_or_else(|| "音MAD 状態がありません".to_string())?
                };
                self.state.borrow_mut().mad_set_step_pitch(step, pitch)?;
                Ok(format!("ステップ {} ピッチ {pitch:+#}", step + 1))
            }
            MadInputField::StepVelocity => {
                let velocity = parse_velocity(raw)?;
                let step = {
                    let guard = self.state.borrow();
                    guard
                        .mad_state()
                        .map(|mad| mad.pattern.selected_step)
                        .ok_or_else(|| "音MAD 状態がありません".to_string())?
                };
                self.state
                    .borrow_mut()
                    .mad_set_step_velocity(step, velocity)?;
                Ok(format!("ステップ {} ベロシティ {velocity}", step + 1))
            }
        }
    }

    fn sync_inputs(&self, window: &mut Window, cx: &mut Context<Self>) {
        let (signature, values) = {
            let guard = self.state.borrow();
            let mad = match guard.mad_state() {
                Some(mad) => mad.clone(),
                None => MadState::default(),
            };
            let selected = selected_slice_id(&mad);
            let slice = selected.as_ref().and_then(|id| mad.slice(id));
            let step = mad.pattern.steps[mad.pattern.selected_step.min(15)].clone();
            let values = [
                format_f64_value(mad.pattern.bpm),
                slice.map(|s| s.pitch.to_string()).unwrap_or_default(),
                slice
                    .map(|s| format_f64_value(s.stretch))
                    .unwrap_or_default(),
                slice
                    .map(|s| format!("{:.1}", s.gain_db))
                    .unwrap_or_default(),
                slice.map(|s| s.start.to_string()).unwrap_or_default(),
                slice.map(|s| s.end.to_string()).unwrap_or_default(),
                slice.map(|s| s.fade_in.to_string()).unwrap_or_default(),
                slice.map(|s| s.fade_out.to_string()).unwrap_or_default(),
                step.pitch.to_string(),
                step.velocity.to_string(),
            ];
            let mut signature = String::new();
            signature.push_str(mad.pattern.bpm.to_bits().to_string().as_str());
            signature.push('|');
            signature.push_str(selected.as_ref().map(SliceId::as_str).unwrap_or("-"));
            signature.push('|');
            for value in &values {
                signature.push_str(value);
                signature.push('|');
            }
            signature.push_str(mad.pattern.selected_step.to_string().as_str());
            (signature, values)
        };
        if *self.inputs_synced.borrow() == signature {
            return;
        }
        let inputs = [
            &self.bpm_input,
            &self.pitch_input,
            &self.stretch_input,
            &self.gain_input,
            &self.start_input,
            &self.end_input,
            &self.fade_in_input,
            &self.fade_out_input,
            &self.step_pitch_input,
            &self.step_velocity_input,
        ];
        for (input, value) in inputs.into_iter().zip(values) {
            input.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        *self.inputs_synced.borrow_mut() = signature;
        cx.notify();
    }

    fn toolbar(&self, tokens: &ThemeTokens, weak: &WeakEntity<Self>) -> Stateful<gpui::Div> {
        let state = self.state.clone();
        let message = self.message.clone();
        let error = self.error.clone();

        // 音声読込（OS ファイル選択）。
        let import_click = {
            let state = state.clone();
            let weak = weak.clone();
            let message = message.clone();
            let error = error.clone();
            move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("音声ファイルを開く".into()),
                });
                let state = state.clone();
                let weak = weak.clone();
                let message = message.clone();
                let error = error.clone();
                cx.spawn(async move |cx| {
                    let outcome = match rx.await {
                        Ok(Ok(Some(paths))) if !paths.is_empty() => {
                            let path = &paths[0];
                            let mut guard = state.borrow_mut();
                            guard.mad_import_audio_file(path).map(|id| {
                                format!("音声を読み込みました: {}（{id}）", path.display())
                            })
                        }
                        Ok(Ok(_)) => Ok("キャンセルしました".into()),
                        Ok(Err(e)) => Err(format!("ファイルダイアログを開けませんでした: {e}")),
                        Err(_) => Err("ファイルダイアログが閉じられました".into()),
                    };
                    record_outcome(&message, &error, outcome);
                    let _ = weak.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
        };

        // 自動スライス。
        let auto_slice_click = {
            let state = state.clone();
            let weak = weak.clone();
            let message = message.clone();
            let error = error.clone();
            move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                let outcome = {
                    let mut guard = state.borrow_mut();
                    guard.mad_auto_slice(-45.0, 100.0).and_then(|ids| {
                        if ids.is_empty() {
                            return Err("有音区間が見つかりません".into());
                        }
                        if let Some(first) = ids.first() {
                            let _ = guard.mad_select_slice(Some(first.clone()));
                        }
                        Ok(format!("自動スライス: {} 件を追加しました", ids.len()))
                    })
                };
                record_outcome(&message, &error, outcome);
                let _ = weak.update(cx, |_, cx| cx.notify());
            }
        };

        let undo_click = {
            let state = state.clone();
            let weak = weak.clone();
            let message = message.clone();
            let error = error.clone();
            move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                let outcome = if state.borrow_mut().mad_undo() {
                    Ok("音MAD Undo".into())
                } else {
                    Err("音MAD Undo 対象がありません".into())
                };
                record_outcome(&message, &error, outcome);
                let _ = weak.update(cx, |_, cx| cx.notify());
            }
        };
        let redo_click = {
            let state = state.clone();
            let weak = weak.clone();
            let message = message.clone();
            let error = error.clone();
            move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                let outcome = if state.borrow_mut().mad_redo() {
                    Ok("音MAD Redo".into())
                } else {
                    Err("音MAD Redo 対象がありません".into())
                };
                record_outcome(&message, &error, outcome);
                let _ = weak.update(cx, |_, cx| cx.notify());
            }
        };
        let preview_click = {
            let state = state.clone();
            let weak = weak.clone();
            let message = message.clone();
            let error = error.clone();
            move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                let outcome = state.borrow_mut().mad_preview();
                record_outcome(&message, &error, outcome);
                let _ = weak.update(cx, |_, cx| cx.notify());
            }
        };
        let stop_click = {
            let state = state.clone();
            let weak = weak.clone();
            let message = message.clone();
            let error = error.clone();
            move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                let outcome = state.borrow_mut().mad_stop_preview();
                record_outcome(&message, &error, outcome);
                let _ = weak.update(cx, |_, cx| cx.notify());
            }
        };

        // WAV 書出（ループ回数＋保存先）。
        let export_click = {
            let state = state.clone();
            let weak = weak.clone();
            let message = message.clone();
            let error = error.clone();
            let loops_input = self.loops_input.clone();
            move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                let raw = loops_input.read(cx).value().trim().to_string();
                let loops = match parse_export_loops(&raw) {
                    Ok(loops) => loops,
                    Err(err) => {
                        record_outcome(&message, &error, Err(err));
                        let _ = weak.update(cx, |_, cx| cx.notify());
                        return;
                    }
                };
                let rx = cx.prompt_for_new_path(&dialog_dir(), Some("mad.wav"));
                let state = state.clone();
                let weak = weak.clone();
                let message = message.clone();
                let error = error.clone();
                cx.spawn(async move |cx| {
                    let outcome = match rx.await {
                        Ok(Ok(Some(path))) => {
                            let mut guard = state.borrow_mut();
                            guard.mad_export_wav(loops, &path)
                        }
                        Ok(Ok(None)) => Ok("キャンセルしました".into()),
                        Ok(Err(e)) => Err(format!("保存ダイアログを開けませんでした: {e}")),
                        Err(_) => Err("保存ダイアログが閉じられました".into()),
                    };
                    record_outcome(&message, &error, outcome);
                    let _ = weak.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
        };

        let mad = self
            .state
            .borrow()
            .mad_state()
            .cloned()
            .unwrap_or_default();
        let can_undo = self.state.borrow().mad_can_undo();
        let can_redo = self.state.borrow().mad_can_redo();
        let active_steps = mad.pattern.steps.iter().filter(|step| step.on).count();
        let ffmpeg_text = match &self.ffmpeg_path {
            Some(path) => format!("ffmpeg: {}", path.display()),
            None => "MP3/FLAC/OGG/M4A は ffmpeg が必要です。WAV は利用できます".to_string(),
        };
        let ffmpeg_available = self.ffmpeg_path.is_some();

        div()
            .id("mad-toolbar")
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(tokens.spacing_sm))
            .px(px(tokens.spacing_md))
            .py(px(tokens.spacing_xs))
            .bg(rgb(tokens.surface))
            .border_b_1()
            .border_color(rgb(tokens.border))
            .child(
                div()
                    .flex_none()
                    .font(ui_font_weight(600.0))
                    .text_size(px(tokens.font_size))
                    .text_color(rgb(tokens.text))
                    .child("音MAD"),
            )
            .child(
                compact_tool_button(
                    "mad-import-audio",
                    "音声を読込",
                    tokens,
                    false,
                    import_click,
                ),
            )
            .child(compact_tool_button(
                "mad-auto-slice",
                "自動スライス",
                tokens,
                false,
                auto_slice_click,
            ))
            .child(
                compact_icon_tool_button(
                    "mad-undo",
                    IconKind::Undo,
                    "音MAD Undo (Ctrl+Z)",
                    tokens,
                    false,
                    undo_click,
                )
                .when(!can_undo, |el| el.opacity(0.5)),
            )
            .child(
                compact_icon_tool_button(
                    "mad-redo",
                    IconKind::Redo,
                    "音MAD Redo (Ctrl+Shift+Z)",
                    tokens,
                    false,
                    redo_click,
                )
                .when(!can_redo, |el| el.opacity(0.5)),
            )
            .child(compact_icon_tool_button(
                "mad-preview",
                IconKind::Play,
                "選択スライス／パターンを試聴",
                tokens,
                false,
                preview_click,
            ))
            .child(compact_icon_tool_button(
                "mad-stop",
                IconKind::Stop,
                "試聴を停止",
                tokens,
                false,
                stop_click,
            ))
            .child(compact_tool_button(
                "mad-export-wav",
                "WAV 書出",
                tokens,
                false,
                export_click,
            ))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(tokens.spacing_xs))
                    .child(text_label("ループ", tokens, TextKind::Muted))
                    .child(
                        div()
                            .id("mad-export-loops")
                            .child(Input::new(&self.loops_input).w(px(44.0))),
                    ),
            )
            .child(
                div()
                    .id("mad-bpm-input")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(tokens.spacing_xs))
                    .child(text_label("BPM", tokens, TextKind::Muted))
                    .child(Input::new(&self.bpm_input).w(px(64.0))),
            )
            .child(
                div()
                    .id("mad-ffmpeg-status")
                    .flex_none()
                    .max_w(px(360.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(tokens.spacing_xs))
                    .child(
                        div()
                            .size(px(6.0))
                            .rounded(px(tokens.radius_pill))
                            .bg(rgb(if ffmpeg_available {
                                tokens.success
                            } else {
                                tokens.text_muted
                            })),
                    )
                    .child(
                        div()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .truncate()
                            .font(mono_font())
                            .text_size(px(tokens.font_size_sm))
                            .text_color(rgb(tokens.text_muted))
                            .child(ffmpeg_text),
                    ),
            )
            .child(badge(format!("ON {active_steps}/16"), tokens))
    }

    fn editor_area(
        &self,
        tokens: &ThemeTokens,
        mad: &MadState,
        weak: &WeakEntity<Self>,
        media: MadEditorMedia,
    ) -> Stateful<Div> {
        let MadEditorMedia {
            media_id: selected_media,
            frames: media_frames,
            rate: media_rate,
            name: media_name,
            peaks,
        } = media;
        let media_name = media_name.as_deref();
        if mad.slices.is_empty() {
            return div()
                .id("mad-editor-area")
                .w_full()
                .flex()
                .flex_col()
                .gap(px(tokens.spacing_sm))
                .p(px(tokens.spacing_md))
                .border_b_1()
                .border_color(rgb(tokens.border))
                .child(empty_state(
                    "音声素材がありません",
                    "「音声を読込」から WAV（MP3/FLAC/OGG/M4A は ffmpeg が必要）を取り込むと、波形・スライス・インスペクタが表示されます。",
                    tokens,
                ));
        }

        let selected = selected_slice_id(mad);
        let selected_slice = selected.as_ref().and_then(|id| mad.slice(id));
        let state = self.state.clone();
        let message = self.message.clone();
        let error = self.error.clone();

        // 波形 Canvas（選択中スライスの元メディア全体＋各有音スライス範囲）。
        let ranges: Vec<(SliceId, u64, u64, bool)> = mad
            .slices
            .iter()
            .filter(|slice| Some(slice.media_id) == selected_media)
            .map(|slice| {
                (
                    slice.id.clone(),
                    slice.start,
                    slice.end,
                    selected.as_ref() == Some(&slice.id),
                )
            })
            .collect();
        let fade_marks = selected_slice
            .filter(|slice| Some(slice.media_id) == selected_media)
            .map(|slice| (slice.start, slice.end, slice.fade_in, slice.fade_out));
        let total_frames = media_frames.max(1);
        // 波形からのクリック選択・分割位置記憶は軽量なので描画前に共有する。
        self.waveform_media.set(selected_media);
        self.waveform_frames.set(total_frames);

        let canvas_tokens = *tokens;
        let canvas_bounds = self.waveform_bounds.clone();
        let wave_canvas = canvas(
            move |bounds, _window, _cx| {
                *canvas_bounds.borrow_mut() = Some((
                    (bounds.origin.x / px(1.0)) as f64,
                    (bounds.origin.y / px(1.0)) as f64,
                    (bounds.size.width / px(1.0)) as f64,
                    (bounds.size.height / px(1.0)) as f64,
                ));
                (ranges.clone(), fade_marks, peaks.clone(), total_frames)
            },
            move |bounds, (ranges, fade_marks, peaks, total_frames), window, _cx| {
                let t = canvas_tokens;
                window.paint_quad(fill(bounds, rgb(t.surface_alt)));
                // 中央ベースライン。
                let mid_y = bounds.center().y;
                window.paint_quad(fill(
                    Bounds {
                        origin: point(bounds.left(), mid_y),
                        size: size(bounds.size.width, px(1.0)),
                    },
                    rgb(t.border),
                ));
                let span = total_frames.max(1) as f32;
                // 選択スライス範囲の面を先に敷く（ピークを隠さない）。
                if let Some((start, end, _, _)) = fade_marks {
                    let x0 = bounds.left() + bounds.size.width * (start as f32 / span);
                    let x1 = bounds.left() + bounds.size.width * (end as f32 / span);
                    let w = (x1 - x0).max(px(2.0));
                    window.paint_quad(fill(
                        Bounds {
                            origin: point(x0, bounds.top()),
                            size: size(w, bounds.size.height),
                        },
                        rgb(mix_color(t.selection, t.surface_alt, 0.55)),
                    ));
                }
                // 非選択スライスの範囲（上下の細いマーカー）。
                for (_, start, end, is_selected) in &ranges {
                    let x0 = bounds.left() + bounds.size.width * (*start as f32 / span);
                    let x1 = bounds.left() + bounds.size.width * (*end as f32 / span);
                    let w = (x1 - x0).max(px(1.0));
                    if !is_selected {
                        window.paint_quad(fill(
                            Bounds {
                                origin: point(x0, bounds.top() + px(3.0)),
                                size: size(w, px(2.0)),
                            },
                            rgb(t.text_muted),
                        ));
                    }
                }
                // ピーク描画。
                let amp = bounds.size.height * 0.40;
                let n = peaks.len().max(1);
                let col_w = (bounds.size.width / n as f32).max(px(1.0));
                for (i, peak) in peaks.iter().enumerate() {
                    let frac = i as f32 / n as f32;
                    let in_sel = fade_marks
                        .map(|(start, end, _, _)| {
                            let sf = start as f32 / span;
                            let ef = end as f32 / span;
                            frac >= sf && frac <= ef
                        })
                        .unwrap_or(true);
                    let color = if in_sel {
                        t.text
                    } else {
                        mix_color(t.text_muted, t.surface_alt, 0.55)
                    };
                    let x = bounds.left() + col_w * i as f32;
                    let top = mid_y - peak.max * amp;
                    let bottom = mid_y - peak.min * amp;
                    let h = (bottom - top).max(px(1.0));
                    window.paint_quad(fill(
                        Bounds {
                            origin: point(x, top),
                            size: size((col_w * 0.72).max(px(1.0)), h),
                        },
                        rgb(color),
                    ));
                }
                // 選択スライス範囲の境界＋フェード目安。
                if let Some((start, end, fade_in, fade_out)) = fade_marks {
                    let x0 = bounds.left() + bounds.size.width * (start as f32 / span);
                    let x1 = bounds.left() + bounds.size.width * (end as f32 / span);
                    let w = (x1 - x0).max(px(2.0));
                    for x in [x0, x1] {
                        window.paint_quad(fill(
                            Bounds {
                                origin: point(x, bounds.top()),
                                size: size(px(2.0), bounds.size.height),
                            },
                            rgb(t.accent),
                        ));
                    }
                    // フェードイン／アウトのハンドル位置（出力フレームを範囲比で近似）。
                    let length = (end.saturating_sub(start)).max(1) as f64;
                    if fade_in > 0 {
                        let frac = (fade_in as f64 / length).clamp(0.0, 1.0) as f32;
                        let x = x0 + w * frac;
                        window.paint_quad(fill(
                            Bounds {
                                origin: point(x, bounds.top()),
                                size: size(px(1.5), px(12.0)),
                            },
                            rgb(t.accent),
                        ));
                    }
                    if fade_out > 0 {
                        let frac = (fade_out as f64 / length).clamp(0.0, 1.0) as f32;
                        let x = x1 - w * frac;
                        window.paint_quad(fill(
                            Bounds {
                                origin: point(x, bounds.top() + bounds.size.height - px(12.0)),
                                size: size(px(1.5), px(12.0)),
                            },
                            rgb(t.accent),
                        ));
                    }
                }
            },
        );

        let waveform_click = {
            let state = state.clone();
            let weak = weak.clone();
            let bounds = self.waveform_bounds.clone();
            let media = self.waveform_media.clone();
            let frames = self.waveform_frames.clone();
            let split_cursor = self.split_cursor.clone();
            let message = message.clone();
            let error = error.clone();
            move |event: &gpui::MouseDownEvent, _window: &mut Window, cx: &mut App| {
                if event.button != gpui::MouseButton::Left {
                    return;
                }
                let Some((bx, _, bw, _)) = *bounds.borrow() else {
                    return;
                };
                let Some(media_id) = media.get() else {
                    return;
                };
                if bw <= 0.0 {
                    return;
                }
                let mx = (event.position.x / px(1.0)) as f64;
                let frac = ((mx - bx) / bw).clamp(0.0, 1.0);
                let total = frames.get().max(1);
                let frame = ((frac * total as f64).floor() as u64).min(total - 1);
                split_cursor.set(Some(frame));
                let outcome = {
                    let mut guard = state.borrow_mut();
                    let hit = guard
                        .mad_state()
                        .and_then(|mad| find_slice_at_frame(&mad.slices, media_id, frame));
                    match hit {
                        Some(id) => guard
                            .mad_select_slice(Some(id.clone()))
                            .map(|_| format!("スライス {id} を選択しました")),
                        None => Ok("波形上にクリックした位置のスライスがありません".into()),
                    }
                };
                record_outcome(&message, &error, outcome);
                let _ = weak.update(cx, |_, cx| cx.notify());
            }
        };

        let media_label = match (media_name, selected_media) {
            (Some(name), _) => name.to_string(),
            (None, _) => "メディア未選択".to_string(),
        };
        let rate_label = media_rate
            .map(|rate| format!("{rate} Hz"))
            .unwrap_or_else(|| "—".to_string());
        let waveform_area = div()
            .id("mad-waveform-canvas")
            .relative()
            .w_full()
            .h(px(WAVEFORM_HEIGHT))
            .rounded(px(tokens.radius_panel))
            .border_1()
            .border_color(rgb(tokens.border))
            .overflow_hidden()
            .cursor_pointer()
            .bg(rgb(tokens.surface_alt))
            .on_mouse_down(gpui::MouseButton::Left, waveform_click)
            .child(wave_canvas.size_full());

        // スライス一覧。
        let slice_list = {
            let mut rows = div()
                .id("mad-slice-list")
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
                        .child(text_label(
                            format!("スライス ({})", mad.slices.len()),
                            tokens,
                            TextKind::Muted,
                        ))
                        .child(badge("非破壊参照", tokens)),
                );
            let list = {
                let mut list = div()
                    .id("mad-slice-rows")
                    .w_full()
                    .max_h(px(188.0))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(tokens.spacing_xs));
                for (index, slice) in mad.slices.iter().enumerate() {
                    let is_selected = selected.as_ref() == Some(&slice.id);
                    let id_for_click = slice.id.clone();
                    let st = state.clone();
                    let wk = weak.clone();
                    let msg = message.clone();
                    let err_cell = error.clone();
                    let row_bg = if is_selected {
                        tokens.accent_soft
                    } else {
                        tokens.surface_alt
                    };
                    let row_border = if is_selected {
                        tokens.accent
                    } else {
                        tokens.border
                    };
                    let row_focus = tokens.focus;
                    let row_hover = if is_selected {
                        tokens.accent_soft
                    } else {
                        tokens.surface
                    };
                    let row = div()
                        .id(("mad-slice-row", index))
                        .aria_label(format!("スライス {}", slice.name))
                        .aria_selected(is_selected)
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(tokens.spacing_sm))
                        .px(px(tokens.spacing_sm))
                        .py(px(tokens.spacing_xs))
                        .rounded(px(tokens.radius))
                        .bg(rgb(row_bg))
                        .border_1()
                        .border_color(rgb(row_border))
                        .cursor_pointer()
                        .focusable()
                        .focus_visible(move |style| style.border_2().border_color(rgb(row_focus)))
                        .hover(move |style| style.bg(rgb(row_hover)))
                        .on_click(move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                            let outcome = st
                                .borrow_mut()
                                .mad_select_slice(Some(id_for_click.clone()))
                                .map(|_| format!("スライス {} を選択しました", id_for_click));
                            record_outcome(&msg, &err_cell, outcome);
                            let _ = wk.update(cx, |_, cx| cx.notify());
                        })
                        .child(
                            div()
                                .flex_none()
                                .h(px(18.0))
                                .px(px(tokens.spacing_xs))
                                .flex()
                                .items_center()
                                .rounded(px(tokens.radius))
                                .bg(rgb(if is_selected {
                                    tokens.accent
                                } else {
                                    tokens.surface
                                }))
                                .font(mono_font())
                                .text_size(px(tokens.font_size_sm))
                                .text_color(rgb(if is_selected {
                                    tokens.on_accent
                                } else {
                                    tokens.text_muted
                                }))
                                .child(slice.id.as_str().to_string()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex()
                                .flex_col()
                                .gap(px(1.0))
                                .child(
                                    div()
                                        .w_full()
                                        .overflow_hidden()
                                        .truncate()
                                        .font(ui_font_weight(500.0))
                                        .text_size(px(tokens.font_size_sm))
                                        .text_color(rgb(tokens.text))
                                        .child(slice.name.clone()),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .overflow_hidden()
                                        .truncate()
                                        .font(mono_font())
                                        .text_size(px(tokens.font_size_sm * 0.92))
                                        .text_color(rgb(tokens.text_muted))
                                        .child(format!(
                                            "{} · {}",
                                            slice_range_label(slice),
                                            slice_params_summary(slice)
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .font(mono_font())
                                .text_size(px(tokens.font_size_sm))
                                .text_color(rgb(if is_selected {
                                    tokens.accent
                                } else {
                                    tokens.text_muted
                                }))
                                .child(format!(
                                    "{:.2}s",
                                    slice.end.saturating_sub(slice.start) as f64
                                        / media_rate.unwrap_or(48_000) as f64
                                )),
                        );
                    list = list.child(row);
                }
                list
            };
            rows = rows.child(list);
            rows
        };

        // スライスインスペクタ。
        let inspector = if let Some(slice) = selected_slice {
            let slice_id = slice.id.clone();
            let reverse_id = slice_id.clone();
            let normalize_id = slice_id.clone();
            let split_id = slice_id.clone();
            let delete_id = slice_id.clone();

            let reverse_click = {
                let st = state.clone();
                let wk = weak.clone();
                let msg = message.clone();
                let err_cell = error.clone();
                let target = !slice.reverse;
                move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                    let outcome = st
                        .borrow_mut()
                        .mad_update_slice(
                            &reverse_id,
                            MadSliceUpdate {
                                reverse: Some(target),
                                ..Default::default()
                            },
                        )
                        .map(|_| format!("リバース: {}", if target { "ON" } else { "OFF" }));
                    record_outcome(&msg, &err_cell, outcome);
                    let _ = wk.update(cx, |_, cx| cx.notify());
                }
            };
            let normalize_click = {
                let st = state.clone();
                let wk = weak.clone();
                let msg = message.clone();
                let err_cell = error.clone();
                let target = !slice.normalize;
                move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                    let outcome = st
                        .borrow_mut()
                        .mad_update_slice(
                            &normalize_id,
                            MadSliceUpdate {
                                normalize: Some(target),
                                ..Default::default()
                            },
                        )
                        .map(|_| format!("正規化: {}", if target { "ON" } else { "OFF" }));
                    record_outcome(&msg, &err_cell, outcome);
                    let _ = wk.update(cx, |_, cx| cx.notify());
                }
            };
            let split_click = {
                let st = state.clone();
                let wk = weak.clone();
                let msg = message.clone();
                let err_cell = error.clone();
                let cursor = self.split_cursor.clone();
                move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                    let outcome = {
                        let mut guard = st.borrow_mut();
                        let at = guard
                            .mad_state()
                            .and_then(|mad| mad.slice(&split_id))
                            .map(|slice| split_point_for(slice, cursor.get()))
                            .ok_or_else(|| "対象スライスが見つかりません".to_string());
                        match at {
                            Ok(at) => guard.mad_split_slice(&split_id, at).map(|new_id| {
                                let _ = guard.mad_select_slice(Some(new_id.clone()));
                                format!("スライスを {at} で分割しました（{new_id}）")
                            }),
                            Err(err) => Err(err),
                        }
                    };
                    record_outcome(&msg, &err_cell, outcome);
                    let _ = wk.update(cx, |_, cx| cx.notify());
                }
            };
            let delete_click = {
                let st = state.clone();
                let wk = weak.clone();
                let msg = message.clone();
                let err_cell = error.clone();
                move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                    let outcome = st
                        .borrow_mut()
                        .mad_delete_slice(&delete_id)
                        .map(|_| format!("スライス {delete_id} を削除しました"));
                    record_outcome(&msg, &err_cell, outcome);
                    let _ = wk.update(cx, |_, cx| cx.notify());
                }
            };

            let pitch_step_click = {
                let st = state.clone();
                let wk = weak.clone();
                let msg = message.clone();
                let err_cell = error.clone();
                let id = slice.id.clone();
                let current = slice.pitch;
                move |delta: i8| {
                    let st = st.clone();
                    let wk = wk.clone();
                    let msg = msg.clone();
                    let err_cell = err_cell.clone();
                    let id = id.clone();
                    move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                        let next = (current as i16 + delta as i16)
                            .clamp(MAD_PITCH_MIN as i16, MAD_PITCH_MAX as i16)
                            as i8;
                        let outcome = st
                            .borrow_mut()
                            .mad_update_slice(
                                &id,
                                MadSliceUpdate {
                                    pitch: Some(next),
                                    ..Default::default()
                                },
                            )
                            .map(|_| format!("ピッチ {next:+}"));
                        record_outcome(&msg, &err_cell, outcome);
                        let _ = wk.update(cx, |_, cx| cx.notify());
                    }
                }
            };
            let pitch_dec = pitch_step_click(-1);
            let pitch_inc = pitch_step_click(1);

            let stretch_step_click = {
                let st = state.clone();
                let wk = weak.clone();
                let msg = message.clone();
                let err_cell = error.clone();
                let id = slice.id.clone();
                let current = slice.stretch;
                move |delta: f64| {
                    let st = st.clone();
                    let wk = wk.clone();
                    let msg = msg.clone();
                    let err_cell = err_cell.clone();
                    let id = id.clone();
                    move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                        let next = ((current + delta).clamp(MAD_STRETCH_MIN, MAD_STRETCH_MAX) * 100.0)
                            .round()
                            / 100.0;
                        let outcome = st
                            .borrow_mut()
                            .mad_update_slice(
                                &id,
                                MadSliceUpdate {
                                    stretch: Some(next),
                                    ..Default::default()
                                },
                            )
                            .map(|_| format!("ストレッチ {next:.2}x"));
                        record_outcome(&msg, &err_cell, outcome);
                        let _ = wk.update(cx, |_, cx| cx.notify());
                    }
                }
            };
            let stretch_dec = stretch_step_click(-0.05);
            let stretch_inc = stretch_step_click(0.05);

            let gain_step_click = {
                let st = state.clone();
                let wk = weak.clone();
                let msg = message.clone();
                let err_cell = error.clone();
                let id = slice.id.clone();
                let current = slice.gain_db;
                move |delta: f32| {
                    let st = st.clone();
                    let wk = wk.clone();
                    let msg = msg.clone();
                    let err_cell = err_cell.clone();
                    let id = id.clone();
                    move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                        let next =
                            (current + delta).clamp(MAD_GAIN_DB_MIN, MAD_GAIN_DB_MAX);
                        let outcome = st
                            .borrow_mut()
                            .mad_update_slice(
                                &id,
                                MadSliceUpdate {
                                    gain_db: Some(next),
                                    ..Default::default()
                                },
                            )
                            .map(|_| format!("ゲイン {next:.1} dB"));
                        record_outcome(&msg, &err_cell, outcome);
                        let _ = wk.update(cx, |_, cx| cx.notify());
                    }
                }
            };
            let gain_dec = gain_step_click(-1.0);
            let gain_inc = gain_step_click(1.0);

            let label_cell = |label: &'static str| {
                div()
                    .w(px(64.0))
                    .flex_none()
                    .font(ui_font())
                    .text_size(px(tokens.font_size_sm))
                    .text_color(rgb(tokens.text_muted))
                    .child(label)
            };
            let small_toggle = |label: &'static str| {
                div()
                    .flex_none()
                    .h(px(24.0))
                    .px(px(tokens.spacing_xs))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(tokens.radius))
                    .bg(rgb(tokens.surface))
                    .border_1()
                    .border_color(rgb(tokens.border))
                    .font(ui_font_weight(600.0))
                    .text_size(px(tokens.font_size_sm))
                    .text_color(rgb(tokens.text))
                    .child(label)
            };

            div()
                .id("mad-inspector")
                .w(px(288.0))
                .flex_none()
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
                        .gap(px(tokens.spacing_xs))
                        .child(badge(slice.id.as_str().to_string(), tokens))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .truncate()
                                .font(ui_font_weight(600.0))
                                .text_size(px(tokens.font_size_sm))
                                .text_color(rgb(tokens.text))
                                .child(slice.name.clone()),
                        )
                        .child(
                            div()
                                .font(mono_font())
                                .text_size(px(tokens.font_size_sm))
                                .text_color(rgb(tokens.text_muted))
                                .child(format!("{} Hz", media_rate.unwrap_or(48_000))),
                        ),
                )
                .child(text_label(
                    format!(
                        "{} · {}",
                        slice_range_label(slice),
                        slice_params_summary(slice)
                    ),
                    tokens,
                    TextKind::Mono,
                ))
                .child(
                    div()
                        .id("mad-range-fields")
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(tokens.spacing_xs))
                        .child(label_cell("範囲"))
                        .child(Input::new(&self.start_input).flex_1().min_w(px(0.0)))
                        .child(
                            div()
                                .flex_none()
                                .font(mono_font())
                                .text_size(px(tokens.font_size_sm))
                                .text_color(rgb(tokens.text_muted))
                                .child(".."),
                        )
                        .child(Input::new(&self.end_input).flex_1().min_w(px(0.0))),
                )
                .child(
                    div()
                        .id("mad-pitch-input")
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(tokens.spacing_xs))
                        .child(label_cell("ピッチ"))
                        .child(compact_tool_button(
                            "mad-pitch-dec",
                            "−",
                            tokens,
                            false,
                            pitch_dec,
                        ))
                        .child(Input::new(&self.pitch_input).flex_1().min_w(px(0.0)))
                        .child(compact_tool_button(
                            "mad-pitch-inc",
                            "+",
                            tokens,
                            false,
                            pitch_inc,
                        )),
                )
                .child(
                    div()
                        .id("mad-stretch-input")
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(tokens.spacing_xs))
                        .child(label_cell("ストレッチ"))
                        .child(compact_tool_button(
                            "mad-stretch-dec",
                            "−",
                            tokens,
                            false,
                            stretch_dec,
                        ))
                        .child(Input::new(&self.stretch_input).flex_1().min_w(px(0.0)))
                        .child(compact_tool_button(
                            "mad-stretch-inc",
                            "+",
                            tokens,
                            false,
                            stretch_inc,
                        )),
                )
                .child(
                    div()
                        .id("mad-gain-input")
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(tokens.spacing_xs))
                        .child(label_cell("ゲイン dB"))
                        .child(compact_tool_button(
                            "mad-gain-dec",
                            "−",
                            tokens,
                            false,
                            gain_dec,
                        ))
                        .child(Input::new(&self.gain_input).flex_1().min_w(px(0.0)))
                        .child(compact_tool_button(
                            "mad-gain-inc",
                            "+",
                            tokens,
                            false,
                            gain_inc,
                        )),
                )
                .child(
                    div()
                        .id("mad-fade-fields")
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(tokens.spacing_xs))
                        .child(label_cell("フェード"))
                        .child(Input::new(&self.fade_in_input).flex_1().min_w(px(0.0)))
                        .child(
                            div()
                                .flex_none()
                                .font(mono_font())
                                .text_size(px(tokens.font_size_sm))
                                .text_color(rgb(tokens.text_muted))
                                .child("/"),
                        )
                        .child(Input::new(&self.fade_out_input).flex_1().min_w(px(0.0))),
                )
                .child(
                    div()
                        .id("mad-slice-toggles")
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(tokens.spacing_xs))
                        .child(compact_tool_button(
                            "mad-slice-reverse",
                            "リバース",
                            tokens,
                            slice.reverse,
                            reverse_click,
                        ))
                        .child(compact_tool_button(
                            "mad-slice-normalize",
                            "正規化",
                            tokens,
                            slice.normalize,
                            normalize_click,
                        ))
                        .child(div().flex_1())
                        .child(small_toggle(if slice.reverse { "REV" } else { "—" })),
                )
                .child(
                    div()
                        .id("mad-slice-actions")
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(tokens.spacing_xs))
                        .child(compact_tool_button(
                            "mad-slice-split",
                            "途中で分割",
                            tokens,
                            false,
                            split_click,
                        ))
                        .child(compact_tool_button(
                            "mad-slice-delete",
                            "削除",
                            tokens,
                            false,
                            delete_click,
                        )),
                )
        } else {
            div()
                .id("mad-inspector")
                .w(px(280.0))
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(tokens.spacing_xs))
                .p(px(tokens.spacing_sm))
                .rounded(px(tokens.radius_panel))
                .bg(rgb(tokens.surface_alt))
                .border_1()
                .border_color(rgb(tokens.border))
                .child(text_label("スライスを選択してください", tokens, TextKind::Muted))
        };

        div()
            .id("mad-editor-area")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(tokens.spacing_sm))
            .p(px(tokens.spacing_md))
            .border_b_1()
            .border_color(rgb(tokens.border))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(tokens.spacing_sm))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(tokens.spacing_sm))
                            .child(text_label(media_label, tokens, TextKind::Muted))
                            .child(badge(rate_label, tokens)),
                    )
                    .child(text_label(
                        format!(
                            "{} frames / {} columns",
                            total_frames,
                            WAVEFORM_COLUMNS
                        ),
                        tokens,
                        TextKind::Mono,
                    )),
            )
            .child(waveform_area)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(tokens.spacing_sm))
                    .child(div().flex_1().min_w(px(0.0)).child(slice_list))
                    .child(inspector),
            )
    }
}

impl EventEmitter<PanelEvent> for MadPanel {}

impl Focusable for MadPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for MadPanel {
    fn panel_name(&self) -> &'static str {
        "MadPanel"
    }
}

impl Panel for MadPanel {
    fn tab_name(&self, _cx: &App) -> Option<gpui::SharedString> {
        Some("音MAD".into())
    }

    fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        "音MAD"
    }
}

impl Render for MadPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_inputs(window, cx);
        let reduce_motion = cx.reduce_motion();
        let weak = cx.weak_entity();
        let (tokens, mad, selected_media, media_frames, media_rate, media_name, peaks) = {
            let guard = self.state.borrow();
            let tokens = ThemeTokens::for_theme(guard.theme());
            let mad = guard.mad_state().cloned().unwrap_or_default();
            let selected = selected_slice_id(&mad);
            let selected_slice = selected.as_ref().and_then(|id| mad.slice(id));
            let media_id = selected_slice.map(|slice| slice.media_id);
            let mut frames = 0u64;
            let mut rate = None;
            let mut name = None;
            if let Some(id) = media_id
                && let Some(daw) = guard.daw_state()
                && let Some(record) = daw.document().media_store().get(id)
            {
                frames = record.frame_count().unwrap_or(0);
                rate = record.sample_rate();
                name = Some(record.original_name().to_string());
            }
            if let Some(slice) = selected_slice {
                frames = frames.max(slice.end);
            }
            frames = frames.max(
                mad.slices
                    .iter()
                    .filter(|s| Some(s.media_id) == media_id)
                    .map(|s| s.end)
                    .max()
                    .unwrap_or(1),
            );
            let mut peaks = Vec::new();
            if let Some(id) = media_id {
                let mut cache = self.peaks_cache.borrow_mut();
                let hit = matches!(
                    &*cache,
                    Some((cached_id, cols, _)) if *cached_id == id && *cols == WAVEFORM_COLUMNS
                );
                if !hit {
                    let computed = guard.mad_peaks(id, WAVEFORM_COLUMNS).unwrap_or_default();
                    *cache = Some((id, WAVEFORM_COLUMNS, computed));
                }
                peaks = cache
                    .as_ref()
                    .map(|(_, _, peaks)| peaks.clone())
                    .unwrap_or_default();
            }
            (
                tokens,
                mad,
                media_id,
                frames.max(1),
                rate,
                name,
                peaks,
            )
        };

        let error = self.error.borrow().clone();
        let message = self.message.borrow().clone();
        let animation_duration = motion_duration(&tokens, reduce_motion);

        let toolbar = self.toolbar(&tokens, &weak);
        let editor = self.editor_area(
            &tokens,
            &mad,
            &weak,
            selected_media,
            media_frames,
            media_rate,
            media_name.as_deref(),
            peaks,
        );

        let state = self.state.clone();
        let message_cell = self.message.clone();
        let error_cell = self.error.clone();

        // 8 パッド。
        let mut pad_section = div()
            .id("mad-pads")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(tokens.spacing_sm))
            .px(px(tokens.spacing_md))
            .py(px(tokens.spacing_sm))
            .border_b_1()
            .border_color(rgb(tokens.border))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(tokens.spacing_sm))
                    .child(text_label("8 パッド", &tokens, TextKind::Title))
                    .child(text_label(
                        "クリックで試聴 · Shift+クリックで選択スライスを割当",
                        &tokens,
                        TextKind::Muted,
                    )),
            );
        let mut pad_rows: Vec<gpui::Div> = Vec::new();
        for row_index in 0..2 {
            let mut row = div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(tokens.spacing_sm));
            for col_index in 0..4 {
                let pad_index = row_index * 4 + col_index;
                let assigned = mad.pads[pad_index].clone();
                let assigned_name = assigned
                    .as_ref()
                    .map(|id| slice_name(&mad.slices, id).to_string());
                let st = state.clone();
                let wk = weak.clone();
                let msg = message_cell.clone();
                let err_cell = error_cell.clone();
                let pad_click = move |event: &gpui::ClickEvent,
                                      _window: &mut Window,
                                      cx: &mut App| {
                    let outcome = {
                        let mut guard = st.borrow_mut();
                        if event.modifiers().shift {
                            let selected = guard
                                .mad_state()
                                .and_then(|mad| mad.selected_slice.clone());
                            match selected {
                                Some(slice) => guard.mad_assign_pad(pad_index, Some(slice)).map(|_| {
                                    format!("パッド {} に割り当てました", pad_index + 1)
                                }),
                                None => Err("割り当てるスライスを選択してください".into()),
                            }
                        } else {
                            let assigned = guard
                                .mad_state()
                                .and_then(|mad| mad.pads[pad_index].clone());
                            match assigned {
                                Some(slice) => guard.mad_preview_slice(&slice),
                                None => Ok(format!("パッド {} は空です", pad_index + 1)),
                            }
                        }
                    };
                    record_outcome(&msg, &err_cell, outcome);
                    let _ = wk.update(cx, |_, cx| cx.notify());
                };
                let is_assigned = assigned.is_some();
                let bg = if is_assigned {
                    mix_color(tokens.accent, tokens.surface_alt, 0.12)
                } else {
                    tokens.surface_alt
                };
                let border = if is_assigned {
                    mix_color(tokens.accent, tokens.border, 0.55)
                } else {
                    tokens.border
                };
                let hover = if is_assigned {
                    mix_color(tokens.accent_soft, tokens.accent, 0.15)
                } else {
                    tokens.surface
                };
                let focus = tokens.focus;
                let pad_aria = format!(
                    "パッド {} {}",
                    pad_index + 1,
                    assigned_name.as_deref().unwrap_or("空")
                );
                let pad = div()
                    .id(PAD_IDS[pad_index])
                    .aria_label(pad_aria)
                    .flex_1()
                    .min_w(px(0.0))
                    .h(px(46.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(tokens.spacing_sm))
                    .px(px(tokens.spacing_sm))
                    .rounded(px(tokens.radius))
                    .bg(rgb(bg))
                    .border_1()
                    .border_color(rgb(border))
                    .cursor_pointer()
                    .focusable()
                    .focus_visible(move |style| style.border_2().border_color(rgb(focus)))
                    .hover(move |style| style.bg(rgb(hover)))
                    .on_click(pad_click)
                    .child(
                        div()
                            .flex_none()
                            .size(px(22.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(tokens.radius))
                            .bg(rgb(if is_assigned {
                                tokens.accent
                            } else {
                                tokens.surface
                            }))
                            .font(mono_font())
                            .text_size(px(tokens.font_size_sm))
                            .text_color(rgb(if is_assigned {
                                tokens.on_accent
                            } else {
                                tokens.text_muted
                            }))
                            .child(format!("{}", pad_index + 1)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .truncate()
                            .font(ui_font_weight(if is_assigned { 500.0 } else { 400.0 }))
                            .text_size(px(tokens.font_size_sm))
                            .text_color(rgb(if is_assigned {
                                tokens.text
                            } else {
                                tokens.text_muted
                            }))
                            .child(assigned_name.unwrap_or_else(|| "空".to_string())),
                    );
                row = row.child(pad);
            }
            pad_rows.push(row);
        }
        for row in pad_rows {
            pad_section = pad_section.child(row);
        }

        // 16 ステップパターン。
        let selected_step = mad.pattern.selected_step.min(MAD_PATTERN_STEPS - 1);
        let active_count = mad.pattern.steps.iter().filter(|step| step.on).count();
        let step_slice_name = mad.pattern.steps[selected_step]
            .slice
            .as_ref()
            .map(|id| slice_name(&mad.slices, id).to_string())
            .unwrap_or_else(|| "なし".to_string());
        let step_toggle_step = selected_step;

        let step_slice_set = {
            let st = state.clone();
            let wk = weak.clone();
            let msg = message_cell.clone();
            let err_cell = error_cell.clone();
            move |slice: Option<SliceId>| {
                let st = st.clone();
                let wk = wk.clone();
                let msg = msg.clone();
                let err_cell = err_cell.clone();
                move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                    let outcome = {
                        let mut guard = st.borrow_mut();
                        let _ = guard.mad_select_step(step_toggle_step);
                        guard
                            .mad_set_step_slice(step_toggle_step, slice.clone())
                            .map(|_| match &slice {
                                Some(id) => format!("ステップ {} スライス {id}", step_toggle_step + 1),
                                None => format!("ステップ {} のスライスをクリア", step_toggle_step + 1),
                            })
                    };
                    record_outcome(&msg, &err_cell, outcome);
                    let _ = wk.update(cx, |_, cx| cx.notify());
                }
            }
        };

        let step_pitch_nudge = {
            let st = state.clone();
            let wk = weak.clone();
            let msg = message_cell.clone();
            let err_cell = error_cell.clone();
            let current = mad.pattern.steps[selected_step].pitch;
            move |delta: i8| {
                let st = st.clone();
                let wk = wk.clone();
                let msg = msg.clone();
                let err_cell = err_cell.clone();
                move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                    let next = (current as i16 + delta as i16)
                        .clamp(MAD_PITCH_MIN as i16, MAD_PITCH_MAX as i16)
                        as i8;
                    let outcome = {
                        let mut guard = st.borrow_mut();
                        let _ = guard.mad_select_step(step_toggle_step);
                        guard
                            .mad_set_step_pitch(step_toggle_step, next)
                            .map(|_| format!("ステップ {} ピッチ {next:+}", step_toggle_step + 1))
                    };
                    record_outcome(&msg, &err_cell, outcome);
                    let _ = wk.update(cx, |_, cx| cx.notify());
                }
            }
        };
        let step_pitch_dec = step_pitch_nudge(-1);
        let step_pitch_inc = step_pitch_nudge(1);

        let step_velocity_nudge = {
            let st = state.clone();
            let wk = weak.clone();
            let msg = message_cell.clone();
            let err_cell = error_cell.clone();
            let current = mad.pattern.steps[selected_step].velocity;
            move |delta: i16| {
                let st = st.clone();
                let wk = wk.clone();
                let msg = msg.clone();
                let err_cell = err_cell.clone();
                move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                    let next = (current as i16 + delta)
                        .clamp(MAD_VELOCITY_MIN as i16, MAD_VELOCITY_MAX as i16)
                        as u8;
                    let outcome = {
                        let mut guard = st.borrow_mut();
                        let _ = guard.mad_select_step(step_toggle_step);
                        guard
                            .mad_set_step_velocity(step_toggle_step, next)
                            .map(|_| format!("ステップ {} ベロシティ {next}", step_toggle_step + 1))
                    };
                    record_outcome(&msg, &err_cell, outcome);
                    let _ = wk.update(cx, |_, cx| cx.notify());
                }
            }
        };
        let step_velocity_dec = step_velocity_nudge(-10);
        let step_velocity_inc = step_velocity_nudge(10);

        let step_clear_click = {
            let st = state.clone();
            let wk = weak.clone();
            let msg = message_cell.clone();
            let err_cell = error_cell.clone();
            move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                let outcome = {
                    let mut guard = st.borrow_mut();
                    let _ = guard.mad_select_step(step_toggle_step);
                    guard
                        .mad_update_step(
                            step_toggle_step,
                            MadStepUpdate {
                                on: Some(false),
                                slice: Some(None),
                                pitch: Some(0),
                                velocity: Some(MAD_DEFAULT_VELOCITY),
                            },
                        )
                        .map(|_| format!("ステップ {} をクリアしました", step_toggle_step + 1))
                };
                record_outcome(&msg, &err_cell, outcome);
                let _ = wk.update(cx, |_, cx| cx.notify());
            }
        };

        let pattern_clear_click = {
            let st = state.clone();
            let wk = weak.clone();
            let msg = message_cell.clone();
            let err_cell = error_cell.clone();
            move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                let outcome = st
                    .borrow_mut()
                    .mad_clear_pattern()
                    .map(|_| "パターンをクリアしました".to_string());
                record_outcome(&msg, &err_cell, outcome);
                let _ = wk.update(cx, |_, cx| cx.notify());
            }
        };

        let mut step_rows: Vec<gpui::Div> = Vec::with_capacity(2);
        let mut current_step_row: Option<gpui::Div> = None;
        for (index, step) in mad.pattern.steps.iter().enumerate() {
            if index % 8 == 0 {
                if let Some(row) = current_step_row.take() {
                    step_rows.push(row);
                }
                current_step_row = Some(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(tokens.spacing_xs)),
                );
            }
            let step_slice_name = step
                .slice
                .as_ref()
                .map(|id| slice_name(&mad.slices, id).to_string())
                .unwrap_or_else(|| "−".to_string());
            let title = if step.slice.is_some() {
                format!(
                    "ステップ {:02} {} {} p{:+} v{}",
                    index + 1,
                    if step.on { "ON" } else { "OFF" },
                    step_slice_name,
                    step.pitch,
                    step.velocity
                )
            } else {
                format!(
                    "ステップ {:02} {} 空",
                    index + 1,
                    if step.on { "ON" } else { "OFF" }
                )
            };
            let is_selected = index == selected_step;
            let on = step.on;
            let st = state.clone();
            let wk = weak.clone();
            let msg = message_cell.clone();
            let err_cell = error_cell.clone();
            let cell_bg = if on {
                tokens.accent
            } else if is_selected {
                tokens.accent_soft
            } else {
                tokens.surface_alt
            };
            let cell_fg = if on {
                tokens.on_accent
            } else if is_selected {
                tokens.accent
            } else {
                tokens.text
            };
            let cell_sub = if on {
                mix_color(tokens.on_accent, tokens.accent, 0.72)
            } else {
                tokens.text_muted
            };
            let cell_border = if is_selected || on {
                tokens.accent
            } else {
                tokens.border
            };
            let hover = if on {
                tokens.accent
            } else {
                tokens.surface
            };
            let focus = tokens.focus;
            let cell = div()
                .id(STEP_IDS[index])
                .aria_label(title)
                .aria_selected(is_selected)
                .flex_1()
                .min_w(px(0.0))
                .h(px(58.0))
                .px(px(3.0))
                .py(px(3.0))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(1.0))
                .rounded(px(tokens.radius))
                .bg(rgb(cell_bg))
                .border_1()
                .border_color(rgb(cell_border))
                .when(is_selected, |el| el.border_2())
                .cursor_pointer()
                .focusable()
                .focus_visible(move |style| style.border_2().border_color(rgb(focus)))
                .hover(move |style| style.bg(rgb(hover)))
                .on_click(move |_ev: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                    let outcome = {
                        let mut guard = st.borrow_mut();
                        let selected = guard
                            .mad_state()
                            .and_then(|mad| mad.selected_slice.clone());
                        let was_on = guard
                            .mad_state()
                            .map(|mad| mad.pattern.steps[index].on)
                            .unwrap_or(false);
                        let _ = guard.mad_select_step(index);
                        guard.mad_toggle_step(index, selected).map(|_| {
                            format!(
                                "ステップ {} を {} にしました",
                                index + 1,
                                if was_on { "OFF" } else { "ON" }
                            )
                        })
                    };
                    record_outcome(&msg, &err_cell, outcome);
                    let _ = wk.update(cx, |_, cx| cx.notify());
                })
                .child(
                    div()
                        .font(mono_font())
                        .text_size(px(10.0))
                        .line_height(relative(1.0))
                        .text_color(rgb(cell_sub))
                        .child(format!("{:02}", index + 1)),
                )
                .child(
                    div()
                        .w_full()
                        .overflow_hidden()
                        .truncate()
                        .text_align(gpui::TextAlign::Center)
                        .font(ui_font_weight(600.0))
                        .text_size(px(tokens.font_size_sm))
                        .line_height(relative(1.1))
                        .text_color(rgb(cell_fg))
                        .child(step_slice_name),
                )
                .child(
                    div()
                        .font(mono_font())
                        .text_size(px(10.0))
                        .line_height(relative(1.0))
                        .text_color(rgb(cell_sub))
                        .child(if on {
                            format!("p{:+} v{}", step.pitch, step.velocity)
                        } else {
                            "OFF".to_string()
                        }),
                );
            if let Some(row) = current_step_row.take() {
                current_step_row = Some(row.child(cell));
            }
        }
        if let Some(row) = current_step_row.take() {
            step_rows.push(row);
        }
        let mut step_grid = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(tokens.spacing_xs));
        for row in step_rows {
            step_grid = step_grid.child(row);
        }

        // ステップ編集エディタ。
        let mut slice_chips = div()
            .id("mad-step-slice-list")
            .w_full()
            .max_h(px(64.0))
            .overflow_y_scroll()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(tokens.spacing_xs));
        for (index, slice) in mad.slices.iter().enumerate() {
            let selected_chip = mad.pattern.steps[selected_step].slice.as_ref() == Some(&slice.id);
            let click = step_slice_set(Some(slice.id.clone()));
            slice_chips = slice_chips.child(compact_tool_button_dyn(
                ("mad-step-slice", index),
                slice.name.clone(),
                &tokens,
                selected_chip,
                click,
            ));
        }
        slice_chips = slice_chips.child(compact_tool_button(
            "mad-step-slice-clear",
            "クリア",
            &tokens,
            mad.pattern.steps[selected_step].slice.is_none(),
            step_slice_set(None),
        ));

        let empty_step = !mad.pattern.steps[selected_step].on
            && mad.pattern.steps[selected_step].slice.is_none();
        let step_editor = div()
            .id("mad-step-editor")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(tokens.spacing_sm))
            .p(px(tokens.spacing_md))
            .rounded(px(tokens.radius_panel))
            .bg(rgb(tokens.surface_alt))
            .border_1()
            .border_color(rgb(tokens.border))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(tokens.spacing_sm))
                    .child(
                        div()
                            .font(ui_font_weight(600.0))
                            .text_size(px(tokens.font_size_sm))
                            .text_color(rgb(tokens.text))
                            .child(format!("選択ステップ {:02}", selected_step + 1)),
                    )
                    .child(badge(
                        format!(
                            "{} · {}",
                            if mad.pattern.steps[selected_step].on { "ON" } else { "OFF" },
                            step_slice_name
                        ),
                        &tokens,
                    ))
                    .child(badge(format!("BPM {:.1}", mad.pattern.bpm), &tokens))
                    .child(text_label(
                        if empty_step {
                            "空ステップ — スライスを選んでセルを ON にします"
                        } else {
                            "スライス・ピッチ・ベロシティを編集"
                        },
                        &tokens,
                        TextKind::Muted,
                    ))
                    .child(div().flex_1())
                    .child(compact_tool_button(
                        "mad-step-clear",
                        "ステップクリア",
                        &tokens,
                        false,
                        step_clear_click,
                    )),
            )
            .child(
                div()
                    .id("mad-step-slice")
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(tokens.spacing_sm))
                    .child(
                        div()
                            .flex_none()
                            .w(px(72.0))
                            .pt(px(4.0))
                            .font(ui_font())
                            .text_size(px(tokens.font_size_sm))
                            .text_color(rgb(tokens.text_muted))
                            .child("スライス"),
                    )
                    .child(div().flex_1().min_w(px(0.0)).child(slice_chips)),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(tokens.spacing_sm))
                    .child(
                        div()
                            .id("mad-step-pitch")
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(tokens.spacing_xs))
                            .child(text_label("ピッチ", &tokens, TextKind::Muted))
                            .child(compact_tool_button(
                                "mad-step-pitch-dec",
                                "−",
                                &tokens,
                                false,
                                step_pitch_dec,
                            ))
                            .child(Input::new(&self.step_pitch_input).w(px(58.0)))
                            .child(compact_tool_button(
                                "mad-step-pitch-inc",
                                "+",
                                &tokens,
                                false,
                                step_pitch_inc,
                            )),
                    )
                    .child(
                        div()
                            .id("mad-step-velocity")
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(tokens.spacing_xs))
                            .child(text_label("ベロシティ", &tokens, TextKind::Muted))
                            .child(compact_tool_button(
                                "mad-step-velocity-dec",
                                "−",
                                &tokens,
                                false,
                                step_velocity_dec,
                            ))
                            .child(Input::new(&self.step_velocity_input).w(px(64.0)))
                            .child(compact_tool_button(
                                "mad-step-velocity-inc",
                                "+",
                                &tokens,
                                false,
                                step_velocity_inc,
                            )),
                    ),
            );

        let pattern_section = div()
            .id("mad-pattern")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(tokens.spacing_sm))
            .p(px(tokens.spacing_md))
            .border_b_1()
            .border_color(rgb(tokens.border))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(tokens.spacing_sm))
                    .child(text_label("16 ステップパターン", &tokens, TextKind::Title))
                    .child(badge(format!("{active_count}/16 ON"), &tokens))
                    .child(badge(format!("{:.1} BPM", mad.pattern.bpm), &tokens))
                    .child(div().flex_1())
                    .child(compact_tool_button(
                        "mad-pattern-clear",
                        "パターンクリア",
                        &tokens,
                        false,
                        pattern_clear_click,
                    )),
            )
            .child(step_grid)
            .child(step_editor);

        // フッター操作ヒント（スクロール内）。
        let hint = div()
            .w_full()
            .px(px(tokens.spacing_md))
            .py(px(tokens.spacing_sm))
            .font(ui_font())
            .text_size(px(tokens.font_size_sm))
            .text_color(rgb(tokens.text_muted))
            .child(
                "WAV は内蔵デコーダで読み込みます。音MAD の編集はすべて Undo/Redo 対象です（Ctrl+Z / Ctrl+Shift+Z）。",
            );

        let content = div()
            .id("mad-scroll")
            .w_full()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .child(editor)
            .child(pad_section)
            .child(pattern_section)
            .child(hint);

        let panel = div()
            .id("mad-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(tokens.background))
            .font(ui_font())
            .text_color(rgb(tokens.text))
            .on_action({
                let state = state.clone();
                let weak = weak.clone();
                let message = message_cell.clone();
                let error = error_cell.clone();
                move |_: &UndoEdit, _window: &mut Window, cx: &mut App| {
                    let outcome = {
                        let mut guard = state.borrow_mut();
                        if guard.mad_undo() {
                            Ok("音MAD Undo".into())
                        } else {
                            Err("音MAD Undo 対象がありません".into())
                        }
                    };
                    record_outcome(&message, &error, outcome);
                    let _ = weak.update(cx, |_, cx| cx.notify());
                }
            })
            .on_action({
                let state = state.clone();
                let weak = weak.clone();
                let message = message_cell.clone();
                let error = error_cell.clone();
                move |_: &RedoEdit, _window: &mut Window, cx: &mut App| {
                    let outcome = {
                        let mut guard = state.borrow_mut();
                        if guard.mad_redo() {
                            Ok("音MAD Redo".into())
                        } else {
                            Err("音MAD Redo 対象がありません".into())
                        }
                    };
                    record_outcome(&message, &error, outcome);
                    let _ = weak.update(cx, |_, cx| cx.notify());
                }
            })
            .child(toolbar)
            .when(!error.is_empty(), |this| {
                this.child(
                    div()
                        .w_full()
                        .px(px(tokens.spacing_md))
                        .pt(px(tokens.spacing_sm))
                        .child(
                            error_card("音MAD", error.clone(), &tokens, None).with_animation(
                                "mad-error",
                                Animation::new(animation_duration)
                                    .with_easing(|t| 1.0 - (1.0 - t).powi(3)),
                                |el, t| el.opacity(t),
                            ),
                        ),
                )
            })
            .when(!message.is_empty() && error.is_empty(), |this| {
                this.child(
                    div()
                        .w_full()
                        .px(px(tokens.spacing_md))
                        .pt(px(tokens.spacing_sm))
                        .child(
                            text_label(message.clone(), &tokens, TextKind::Muted).with_animation(
                                "mad-message",
                                Animation::new(animation_duration)
                                    .with_easing(|t| 1.0 - (1.0 - t).powi(2)),
                                |el, t| el.opacity(t),
                            ),
                        ),
                )
            })
            .child(content);
        panel
    }
}

/// 補助関数の単体テスト（GPUI を開かずに検証できる純粋ロジック）。
#[cfg(test)]
mod tests {
    use super::*;

    fn media(hex: char) -> MediaId {
        MediaId::parse_hex(&hex.to_string().repeat(64)).unwrap()
    }

    fn slice(id: &str, media_id: MediaId, start: u64, end: u64) -> MadSlice {
        MadSlice::new(id, format!("{id}.wav"), media_id, start, end)
    }

    #[test]
    fn numeric_inputs_validate_ranges_and_non_finite_values() {
        assert_eq!(parse_pitch("0"), Ok(0));
        assert_eq!(parse_pitch("24"), Ok(24));
        assert_eq!(parse_pitch("-24"), Ok(-24));
        assert!(parse_pitch("25").is_err());
        assert!(parse_pitch("-25").is_err());
        assert!(parse_pitch("abc").is_err());

        assert_eq!(parse_stretch("1.0"), Ok(1.0));
        assert_eq!(parse_stretch("0.25"), Ok(0.25));
        assert_eq!(parse_stretch("4"), Ok(4.0));
        assert!(parse_stretch("0.24").is_err());
        assert!(parse_stretch("NaN").is_err());
        assert!(parse_stretch("inf").is_err());

        assert_eq!(parse_gain("0"), Ok(0.0));
        assert_eq!(parse_gain("-60"), Ok(-60.0));
        assert_eq!(parse_gain("24"), Ok(24.0));
        assert!(parse_gain("24.1").is_err());
        assert!(parse_gain("NaN").is_err());

        assert_eq!(parse_frame("0"), Ok(0));
        assert_eq!(parse_frame("4800"), Ok(4800));
        assert!(parse_frame("-1").is_err());

        assert_eq!(parse_bpm("120"), Ok(120.0));
        assert_eq!(parse_bpm("400"), Ok(400.0));
        assert!(parse_bpm("19.9").is_err());
        assert!(parse_bpm("NaN").is_err());

        assert_eq!(parse_velocity("1"), Ok(1));
        assert_eq!(parse_velocity("127"), Ok(127));
        assert!(parse_velocity("0").is_err());
        assert!(parse_velocity("128").is_err());
        assert!(parse_velocity("x").is_err());

        assert_eq!(parse_export_loops(""), Ok(1));
        assert_eq!(parse_export_loops("1"), Ok(1));
        assert_eq!(parse_export_loops("64"), Ok(64));
        assert!(parse_export_loops("0").is_err());
        assert!(parse_export_loops("65").is_err());
        assert!(parse_export_loops("-2").is_err());
    }

    #[test]
    fn waveform_hit_test_prefers_smallest_overlapping_slice_of_same_media() {
        let a = media('a');
        let b = media('b');
        let slices = vec![
            slice("s1", a, 0, 1000),
            slice("s2", a, 200, 400),
            slice("s3", b, 0, 1000),
        ];
        assert_eq!(find_slice_at_frame(&slices, a, 300), Some(SliceId::new("s2")));
        assert_eq!(find_slice_at_frame(&slices, a, 800), Some(SliceId::new("s1")));
        assert_eq!(find_slice_at_frame(&slices, a, 1000), None);
        assert_eq!(find_slice_at_frame(&slices, a, 400), Some(SliceId::new("s1")));
        assert_eq!(find_slice_at_frame(&slices, b, 300), Some(SliceId::new("s3")));
    }

    #[test]
    fn split_point_uses_inside_click_or_midpoint_fallback() {
        let s = slice("s1", media('a'), 100, 500);
        assert_eq!(split_point_for(&s, Some(300)), 300);
        assert_eq!(split_point_for(&s, Some(100)), 300);
        assert_eq!(split_point_for(&s, Some(500)), 300);
        assert_eq!(split_point_for(&s, None), 300);
    }

    #[test]
    fn summaries_describe_slice_ranges_and_parameters() {
        let mut s = slice("s1", media('a'), 120, 480);
        assert_eq!(slice_range_label(&s), "120..480");
        assert_eq!(slice_params_summary(&s), "既定");
        s.pitch = 3;
        s.stretch = 1.5;
        s.reverse = true;
        s.gain_db = -3.0;
        s.normalize = true;
        let summary = slice_params_summary(&s);
        assert!(summary.contains("P+3"), "{summary}");
        assert!(summary.contains("S1.50x"), "{summary}");
        assert!(summary.contains("Rev"), "{summary}");
        assert!(summary.contains("-3.0dB"), "{summary}");
        assert!(summary.contains("Norm"), "{summary}");
    }

    #[test]
    fn record_outcome_routes_message_and_error_exclusively() {
        let message = Rc::new(RefCell::new(String::new()));
        let error = Rc::new(RefCell::new(String::new()));
        record_outcome(&message, &error, Ok("ok".into()));
        assert_eq!(message.borrow().as_str(), "ok");
        assert!(error.borrow().is_empty());
        record_outcome(&message, &error, Err("bad".into()));
        assert!(message.borrow().is_empty());
        assert_eq!(error.borrow().as_str(), "bad");
        record_outcome(&message, &error, Ok("recovered".into()));
        assert_eq!(message.borrow().as_str(), "recovered");
        assert!(error.borrow().is_empty());
    }

    #[test]
    fn reduced_motion_collapses_panel_transition_duration() {
        let tokens = ThemeTokens::dark();
        assert_eq!(motion_duration(&tokens, true), Duration::ZERO);
        assert_eq!(motion_duration(&tokens, false), tokens.motion.duration_small);
        assert!(motion_duration(&tokens, false) > Duration::ZERO);
    }
}
