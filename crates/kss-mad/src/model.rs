//! 音MAD のデータモデル。
//!
//! スライスは非破壊メディア（[`MediaId`]）への参照とフレーム範囲・適用パラメータで表現する。
//! パッド（8）とパターン（16 ステップ）はスライス ID を参照する。すべての参照整合と
//! 値域は状態変更・JSON 読込の前に検証する。

use std::fmt;

use kss_core::{MediaId, MediaStore};

use crate::state::MadState;

use crate::error::{MadError, Result};

/// パッド数。
pub const MAD_PADS: usize = 8;
/// パターンのステップ数。
pub const MAD_PATTERN_STEPS: usize = 16;
/// パターン BPM の下限。
pub const MAD_BPM_MIN: f64 = 20.0;
/// パターン BPM の上限。
pub const MAD_BPM_MAX: f64 = 400.0;
/// スライス名の最大文字数。
pub const MAD_SLICE_NAME_MAX_CHARS: usize = 200;
/// ピッチ（半音）の下限。
pub const MAD_PITCH_MIN: i8 = -24;
/// ピッチ（半音）の上限。
pub const MAD_PITCH_MAX: i8 = 24;
/// タイムストレッチ倍率の下限。
pub const MAD_STRETCH_MIN: f64 = 0.25;
/// タイムストレッチ倍率の上限。
pub const MAD_STRETCH_MAX: f64 = 4.0;
/// ゲインの下限（dB）。
pub const MAD_GAIN_DB_MIN: f32 = -60.0;
/// ゲインの上限（dB）。
pub const MAD_GAIN_DB_MAX: f32 = 24.0;
/// ベロシティの下限。
pub const MAD_VELOCITY_MIN: u8 = 1;
/// ベロシティの上限。
pub const MAD_VELOCITY_MAX: u8 = 127;
/// 既定 BPM。
pub const MAD_DEFAULT_BPM: f64 = 120.0;
/// 既定ベロシティ。
pub const MAD_DEFAULT_VELOCITY: u8 = 100;

/// スライス ID。`[A-Za-z0-9_-]{1,64}`。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SliceId(pub String);

impl SliceId {
    /// 文字列から ID を作る（形式はここでは検証しない。状態側で検証する）。
    pub fn new(id: impl Into<String>) -> Self {
        SliceId(id.into())
    }

    /// 文字列参照。
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SliceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// スライス ID の形式を検証する。
pub fn validate_slice_id(id: &str) -> Result<()> {
    let valid = (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !valid {
        return Err(MadError::InvalidInput(format!(
            "slice id must match [A-Za-z0-9_-]{{1,64}}, got {id:?}"
        )));
    }
    Ok(())
}

/// 音声スライス（非破壊参照＋パラメータ）。
///
/// 別名として [`AudioSlice`] も提供する。
#[derive(Debug, Clone, PartialEq)]
pub struct MadSlice {
    /// 一意なスライス ID。
    pub id: SliceId,
    /// 表示名（空でなく最大 200 文字）。
    pub name: String,
    /// 元メディアの [`MediaId`]。
    pub media_id: MediaId,
    /// 元メディアのネイティブ SR フレーム位置（開始、含む）。
    pub start: u64,
    /// 元メディアのネイティブ SR フレーム位置（終了、含まない）。
    pub end: u64,
    /// ピッチ（半音、-24..=24）。
    pub pitch: i8,
    /// タイムストレッチ倍率（0.25..=4.0、1.0 で無伸縮）。
    pub stretch: f64,
    /// 時間・ピッチ処理後の波形を反転。
    pub reverse: bool,
    /// ゲイン（dB、-60.0..=24.0）。
    pub gain_db: f32,
    /// フェードイン（出力フレーム）。
    pub fade_in: u64,
    /// フェードアウト（出力フレーム）。
    pub fade_out: u64,
    /// フェード後のピークを 1.0 へ正規化。
    pub normalize: bool,
}

/// 音声スライスの別名。
pub type AudioSlice = MadSlice;
/// スライス ID の別名。
pub type AudioSliceId = SliceId;

impl MadSlice {
    /// 既定パラメータのスライスを作る（範囲と ID・名前のみ指定）。
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        media_id: MediaId,
        start: u64,
        end: u64,
    ) -> Self {
        MadSlice {
            id: SliceId::new(id),
            name: name.into(),
            media_id,
            start,
            end,
            pitch: 0,
            stretch: 1.0,
            reverse: false,
            gain_db: 0.0,
            fade_in: 0,
            fade_out: 0,
            normalize: false,
        }
    }
}

/// スライス更新内容。`None` のフィールドは変更しない。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MadSliceUpdate {
    pub name: Option<String>,
    pub start: Option<u64>,
    pub end: Option<u64>,
    pub pitch: Option<i8>,
    pub stretch: Option<f64>,
    pub reverse: Option<bool>,
    pub gain_db: Option<f32>,
    pub fade_in: Option<u64>,
    pub fade_out: Option<u64>,
    pub normalize: Option<bool>,
}

/// 別名。
pub type SliceUpdate = MadSliceUpdate;

/// 1 ステップ分のパターン設定。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MadStep {
    /// 発音 ON/OFF。
    pub on: bool,
    /// 使用スライス（`on == true` なら必須、`on == false` では `None` 可）。
    pub slice: Option<SliceId>,
    /// ステップ加算ピッチ（半音、-24..=24）。
    pub pitch: i8,
    /// ベロシティ（1..=127）。
    pub velocity: u8,
}

impl Default for MadStep {
    fn default() -> Self {
        MadStep {
            on: false,
            slice: None,
            pitch: 0,
            velocity: MAD_DEFAULT_VELOCITY,
        }
    }
}

/// 16 ステップパターン。
#[derive(Debug, Clone, PartialEq)]
pub struct MadPattern {
    pub bpm: f64,
    pub selected_step: usize,
    pub steps: [MadStep; MAD_PATTERN_STEPS],
}

impl Default for MadPattern {
    fn default() -> Self {
        MadPattern {
            bpm: MAD_DEFAULT_BPM,
            selected_step: 0,
            steps: std::array::from_fn(|_| MadStep::default()),
        }
    }
}

/// ステップ更新内容。
///
/// `slice: Some(None)` はスライスのクリア、`slice: None` は変更しない。
/// スライスをクリアした場合、そのステップは OFF になる。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MadStepUpdate {
    pub on: Option<bool>,
    pub slice: Option<Option<SliceId>>,
    pub pitch: Option<i8>,
    pub velocity: Option<u8>,
}

/// 別名。
pub type StepUpdate = MadStepUpdate;

/// スライス名を検証する。
pub fn validate_slice_name(name: &str) -> Result<()> {
    let len = name.chars().count();
    if name.is_empty() {
        return Err(MadError::InvalidInput(
            "slice name must not be empty".into(),
        ));
    }
    if len > MAD_SLICE_NAME_MAX_CHARS {
        return Err(MadError::InvalidInput(format!(
            "slice name must be at most {MAD_SLICE_NAME_MAX_CHARS} chars, got {len}"
        )));
    }
    Ok(())
}

/// スライス 1 件の値域とメディア参照を検証する（ID 重複は状態側で検査）。
pub fn validate_slice(slice: &MadSlice, media: &MediaStore) -> Result<()> {
    validate_slice_id(&slice.id.0)?;
    validate_slice_name(&slice.name)?;
    let record = media
        .get(slice.media_id)
        .ok_or(MadError::MediaNotFound(slice.media_id))?;
    if slice.start >= slice.end {
        return Err(MadError::InvalidInput(format!(
            "slice {} range must satisfy start < end, got {}..{}",
            slice.id, slice.start, slice.end
        )));
    }
    if let Some(frame_count) = record.frame_count()
        && slice.end > frame_count
    {
        return Err(MadError::InvalidInput(format!(
            "slice {} end {} exceeds media frame count {frame_count}",
            slice.id, slice.end
        )));
    }
    if !(MAD_PITCH_MIN..=MAD_PITCH_MAX).contains(&slice.pitch) {
        return Err(MadError::InvalidInput(format!(
            "slice {} pitch must be in {MAD_PITCH_MIN}..={MAD_PITCH_MAX}, got {}",
            slice.id, slice.pitch
        )));
    }
    if !slice.stretch.is_finite() || !(MAD_STRETCH_MIN..=MAD_STRETCH_MAX).contains(&slice.stretch) {
        return Err(MadError::InvalidInput(format!(
            "slice {} stretch must be finite and in {MAD_STRETCH_MIN}..={MAD_STRETCH_MAX}, got {}",
            slice.id, slice.stretch
        )));
    }
    if !slice.gain_db.is_finite() || !(MAD_GAIN_DB_MIN..=MAD_GAIN_DB_MAX).contains(&slice.gain_db) {
        return Err(MadError::InvalidInput(format!(
            "slice {} gain_db must be finite and in {MAD_GAIN_DB_MIN}..={MAD_GAIN_DB_MAX}, got {}",
            slice.id, slice.gain_db
        )));
    }
    Ok(())
}

/// ステップ 1 件の値域と参照整合を検証する。
pub fn validate_step(step: &MadStep, step_index: usize, slices: &[MadSlice]) -> Result<()> {
    if !(MAD_PITCH_MIN..=MAD_PITCH_MAX).contains(&step.pitch) {
        return Err(MadError::InvalidInput(format!(
            "step {step_index} pitch must be in {MAD_PITCH_MIN}..={MAD_PITCH_MAX}, got {}",
            step.pitch
        )));
    }
    if !(MAD_VELOCITY_MIN..=MAD_VELOCITY_MAX).contains(&step.velocity) {
        return Err(MadError::InvalidInput(format!(
            "step {step_index} velocity must be in {MAD_VELOCITY_MIN}..={MAD_VELOCITY_MAX}, got {}",
            step.velocity
        )));
    }
    if let Some(slice_id) = &step.slice
        && !slices.iter().any(|s| &s.id == slice_id)
    {
        return Err(MadError::SliceNotFound(slice_id.to_string()));
    }
    if step.on && step.slice.is_none() {
        return Err(MadError::InvalidInput(format!(
            "step {step_index} is on but has no slice"
        )));
    }
    Ok(())
}

/// パターンの値域と参照整合を検証する。
pub fn validate_pattern(pattern: &MadPattern, slices: &[MadSlice]) -> Result<()> {
    if !pattern.bpm.is_finite() || !(MAD_BPM_MIN..=MAD_BPM_MAX).contains(&pattern.bpm) {
        return Err(MadError::InvalidInput(format!(
            "pattern bpm must be finite and in {MAD_BPM_MIN}..={MAD_BPM_MAX}, got {}",
            pattern.bpm
        )));
    }
    if pattern.selected_step >= MAD_PATTERN_STEPS {
        return Err(MadError::InvalidInput(format!(
            "selected_step must be in 0..={}, got {}",
            MAD_PATTERN_STEPS - 1,
            pattern.selected_step
        )));
    }
    for (index, step) in pattern.steps.iter().enumerate() {
        validate_step(step, index, slices)?;
    }
    Ok(())
}

/// 状態全体（スライス・パッド・パターン・選択スライス）の整合を検証する。
pub fn validate_state(state: &MadState, media: &MediaStore) -> Result<()> {
    for (index, slice) in state.slices.iter().enumerate() {
        validate_slice(slice, media)?;
        if state.slices[..index].iter().any(|s| s.id == slice.id) {
            return Err(MadError::DuplicateId(slice.id.to_string()));
        }
    }
    for (pad, assigned) in state.pads.iter().enumerate() {
        if let Some(slice_id) = assigned
            && !state.slices.iter().any(|s| &s.id == slice_id)
        {
            return Err(MadError::InvalidInput(format!(
                "pad {pad} references missing slice {slice_id}"
            )));
        }
    }
    validate_pattern(&state.pattern, &state.slices)?;
    if let Some(selected) = &state.selected_slice
        && !state.slices.iter().any(|s| &s.id == selected)
    {
        return Err(MadError::InvalidInput(format!(
            "selected_slice references missing slice {selected}"
        )));
    }
    Ok(())
}

/// 文字列を最大文字数に切り詰める（文字境界安全）。
pub(crate) fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        s.chars().take(max_chars).collect()
    }
}

/// 基底名と番号から 200 文字以内の表示名を作る。
pub(crate) fn numbered_name(base: &str, number: usize) -> String {
    let suffix = format!(" #{number}");
    let suffix_chars = suffix.chars().count();
    let trimmed = truncate_chars(base, MAD_SLICE_NAME_MAX_CHARS.saturating_sub(suffix_chars));
    format!("{trimmed}{suffix}")
}
