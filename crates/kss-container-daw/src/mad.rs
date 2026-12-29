//! 音MAD（`kss-mad`）の状態・編集・レンダリング・JSON を `DawState` へ統合する窓口。
//!
//! `MadState` は `DawState` が所有し、原本バイト列は既存の非破壊
//! `MediaStore`（`daw_document.media`）へ登録する。編集系 API は失敗時に
//! 状態・履歴を変更せず、表示可能なエラーを返して `last_error` に記録する。

use std::path::Path;

use kss_core::MediaId;
use kss_engine::decode_audio_bytes_with_hint;
use kss_mad::validate_slice_name;
use serde_json::Value;

use crate::{DawState, Result, err};

pub use kss_mad::{
    FrameRange, MAD_DEFAULT_BPM, MAD_DEFAULT_VELOCITY, MAD_GAIN_DB_MAX, MAD_GAIN_DB_MIN,
    MAD_HISTORY_LIMIT, MAD_MAX_LOOPS, MAD_PITCH_MAX, MAD_PITCH_MIN, MAD_SCHEMA_VERSION,
    MAD_STRETCH_MAX, MAD_STRETCH_MIN, MAD_VELOCITY_MAX, MAD_VELOCITY_MIN, MadError, MadPattern,
    MadSlice, MadSliceUpdate, MadState, MadStep, MadStepUpdate, SilenceDetectParams, SliceId,
    mad_from_json, mad_from_json_str, mad_to_json, mad_to_json_string,
};

/// 元メディアを 1 スライスとして取り込むときの開始フレーム。
pub const MAD_WHOLE_SLICE_START: u64 = 0;

/// 波形表示用の 1 列分のピーク（全チャンネルの最小値・最大値）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MadPeak {
    /// 最小値。
    pub min: f32,
    /// 最大値。
    pub max: f32,
}

impl MadPeak {
    /// 無音ピーク。
    pub const ZERO: Self = Self { min: 0.0, max: 0.0 };

    /// 絶対値の最大値。
    pub fn abs_max(self) -> f32 {
        self.min.abs().max(self.max.abs())
    }
}

fn silence_params(threshold_db: f64, min_ms: f64) -> kss_mad::Result<SilenceDetectParams> {
    let params = SilenceDetectParams {
        threshold_db,
        min_slice_ms: min_ms,
        ..SilenceDetectParams::default()
    };
    params.validate()?;
    Ok(params)
}

fn compute_source_peaks(source: &kss_engine::AudioBuffer, columns: usize) -> Vec<MadPeak> {
    let frames = source.frames();
    if columns == 0 || frames == 0 {
        return Vec::new();
    }
    let channels = source.channels() as usize;
    let samples = source.samples();
    let mut peaks = Vec::with_capacity(columns);
    for col in 0..columns {
        let start = col * frames / columns;
        let end = (col + 1) * frames / columns;
        let mut peak = MadPeak::ZERO;
        for frame in start..end {
            let base = frame * channels;
            for ch in 0..channels {
                let value = samples[base + ch];
                if value < peak.min {
                    peak.min = value;
                }
                if value > peak.max {
                    peak.max = value;
                }
            }
        }
        peaks.push(peak);
    }
    peaks
}

impl DawState {
    fn finish_mad<T>(&mut self, result: kss_mad::Result<T>) -> Result<T> {
        match result {
            Ok(value) => {
                self.last_error = None;
                Ok(value)
            }
            Err(error) => {
                let message = error.to_string();
                self.last_error = Some(message.clone());
                Err(message)
            }
        }
    }

    fn decode_mad_media(&self, media_id: MediaId) -> kss_mad::Result<kss_engine::AudioBuffer> {
        let store = self.editor.document().media_store();
        let record = store
            .get(media_id)
            .ok_or(MadError::MediaNotFound(media_id))?;
        let bytes = store
            .bytes(media_id)
            .ok_or(MadError::MediaNotFound(media_id))?;
        decode_audio_bytes_with_hint(bytes, record.original_name()).map_err(MadError::from)
    }

    fn resolve_mad_media(&self) -> kss_mad::Result<MediaId> {
        if let Some(selected) = &self.mad.selected_slice
            && let Some(slice) = self.mad.slice(selected)
        {
            return Ok(slice.media_id);
        }
        if let Some(slice) = self.mad.slices.first() {
            return Ok(slice.media_id);
        }
        let store = self.editor.document().media_store();
        let mut ids = store.ids();
        match (ids.next(), ids.next()) {
            (Some(id), None) => Ok(id),
            (Some(_), Some(_)) => Err(MadError::InvalidInput(
                "no slice selected; select a slice or import audio first".into(),
            )),
            _ => Err(MadError::InvalidInput(
                "no audio loaded; import a WAV/audio file first".into(),
            )),
        }
    }

    fn mad_import_audio_bytes_inner(
        &mut self,
        name: &str,
        bytes: Vec<u8>,
        source_path: Option<String>,
    ) -> kss_mad::Result<SliceId> {
        validate_slice_name(name)?;
        let buffer = decode_audio_bytes_with_hint(&bytes, name).map_err(MadError::from)?;
        let frames = buffer.frames() as u64;
        if frames == 0 {
            return Err(MadError::InvalidInput(format!(
                "{name}: audio buffer is empty"
            )));
        }
        let media_id = self
            .editor
            .document_mut()
            .import_media_with_source(
                source_path,
                name,
                bytes,
                Some(buffer.sample_rate()),
                buffer.channels(),
                Some(frames),
            )
            .map_err(MadError::from)?;
        let id = self.mad.next_slice_id();
        let slice = MadSlice::new(id.0.clone(), name, media_id, MAD_WHOLE_SLICE_START, frames);
        {
            let media = self.editor.document().media_store();
            self.mad.add_slice(slice, media)?;
        }
        self.mad.select_slice(Some(id.clone()))?;
        Ok(id)
    }

    fn mad_import_audio_file_inner(&mut self, path: &Path) -> kss_mad::Result<SliceId> {
        let bytes = std::fs::read(path).map_err(|source| {
            MadError::InvalidInput(format!("{} を読み取れません: {source}", path.display()))
        })?;
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "audio.wav".into());
        self.mad_import_audio_bytes_inner(&name, bytes, Some(path.to_string_lossy().into_owned()))
    }

    fn mad_auto_slice_inner(
        &mut self,
        threshold_db: f64,
        min_ms: f64,
    ) -> kss_mad::Result<Vec<SliceId>> {
        let params = silence_params(threshold_db, min_ms)?;
        let media_id = self.resolve_mad_media()?;
        let source = self.decode_mad_media(media_id)?;
        let media = self.editor.document().media_store();
        self.mad.auto_slice_media(media, media_id, &source, params)
    }

    fn mad_auto_slice_media_inner(
        &mut self,
        media_id: MediaId,
        params: SilenceDetectParams,
    ) -> kss_mad::Result<Vec<SliceId>> {
        params.validate()?;
        let source = self.decode_mad_media(media_id)?;
        let media = self.editor.document().media_store();
        self.mad.auto_slice_media(media, media_id, &source, params)
    }

    fn mad_restore_from_json_inner(&mut self, value: &Value) -> kss_mad::Result<()> {
        let media = self.editor.document().media_store();
        let parsed = kss_mad::mad_from_json(value, media)?;
        self.mad.replace_with(parsed, media)
    }

    // ---- 参照・インポート ----

    /// 現在の音MAD 状態（読み取り専用）。
    pub fn mad(&self) -> &MadState {
        &self.mad
    }

    /// 現在の音MAD 状態への可変参照（低レベル操作用）。
    pub fn mad_mut(&mut self) -> &mut MadState {
        &mut self.mad
    }

    /// 音声ファイルをデコードし、非破壊 `MediaStore` へ原本を登録して
    /// 全区間 `[0, frames)` のスライスを 1 件追加する。
    pub fn mad_import_audio_file(&mut self, path: &Path) -> Result<SliceId> {
        let result = self.mad_import_audio_file_inner(path);
        self.finish_mad(result)
    }

    /// 音声バイト列をデコードし、非破壊 `MediaStore` へ原本を登録して
    /// 全区間 `[0, frames)` のスライスを 1 件追加する。
    ///
    /// デコード失敗時はメディア・スライス・履歴のいずれも変更しない。
    pub fn mad_import_audio_bytes(
        &mut self,
        name: &str,
        bytes: Vec<u8>,
        source_path: Option<String>,
    ) -> Result<SliceId> {
        let result = self.mad_import_audio_bytes_inner(name, bytes, source_path);
        self.finish_mad(result)
    }

    /// 仕様上の別名（[`DawState::mad_import_audio_file`] と同じ）。
    pub fn import_mad_audio_file(&mut self, path: &Path) -> Result<SliceId> {
        self.mad_import_audio_file(path)
    }

    /// 仕様上の別名（[`DawState::mad_import_audio_bytes`] と同じ）。
    pub fn import_mad_audio_bytes(
        &mut self,
        name: &str,
        bytes: Vec<u8>,
        source_path: Option<String>,
    ) -> Result<SliceId> {
        self.mad_import_audio_bytes(name, bytes, source_path)
    }

    // ---- スライス編集 ----

    /// スライスを追加する（Undo 対象、検証失敗時は不変）。
    pub fn add_mad_slice(&mut self, slice: MadSlice) -> Result<()> {
        let result = {
            let media = self.editor.document().media_store();
            self.mad.add_slice(slice, media)
        };
        self.finish_mad(result)
    }

    /// 別名（[`DawState::add_mad_slice`] と同じ）。
    pub fn mad_add_slice(&mut self, slice: MadSlice) -> Result<()> {
        self.add_mad_slice(slice)
    }

    /// スライスを更新する（Undo 対象、検証失敗時は不変）。
    pub fn update_mad_slice(&mut self, id: &SliceId, update: MadSliceUpdate) -> Result<()> {
        let result = {
            let media = self.editor.document().media_store();
            self.mad.update_slice(id, update, media)
        };
        self.finish_mad(result)
    }

    /// 別名（[`DawState::update_mad_slice`] と同じ）。
    pub fn mad_update_slice(&mut self, id: &SliceId, update: MadSliceUpdate) -> Result<()> {
        self.update_mad_slice(id, update)
    }

    /// スライスを削除し、参照するパッド・ステップを原子的に解除する（Undo 対象）。
    pub fn delete_mad_slice(&mut self, id: &SliceId) -> Result<()> {
        let result = self.mad.delete_slice(id);
        self.finish_mad(result)
    }

    /// 別名（[`DawState::delete_mad_slice`] と同じ）。
    pub fn mad_delete_slice(&mut self, id: &SliceId) -> Result<()> {
        self.delete_mad_slice(id)
    }

    /// スライスをフレーム位置で 2 つに分割する（1 履歴）。
    pub fn split_mad_slice(&mut self, id: &SliceId, at: u64) -> Result<SliceId> {
        let result = self.mad.split_slice(id, at);
        self.finish_mad(result)
    }

    /// 検出済み範囲を 1 操作でスライスとして追加する。
    pub fn auto_slice_mad_ranges(
        &mut self,
        media_id: MediaId,
        ranges: &[FrameRange],
    ) -> Result<Vec<SliceId>> {
        let result = {
            let media = self.editor.document().media_store();
            self.mad.auto_slice_ranges(media, media_id, ranges)
        };
        self.finish_mad(result)
    }

    /// 指定メディアの無音区間を検出し、1 操作でスライスを追加する（Undo 対象）。
    pub fn auto_slice_mad_media(
        &mut self,
        media_id: MediaId,
        params: SilenceDetectParams,
    ) -> Result<Vec<SliceId>> {
        let result = self.mad_auto_slice_media_inner(media_id, params);
        self.finish_mad(result)
    }

    /// 選択中スライスの元メディア（無ければ最後に取り込んだメディア／単一メディア）に
    /// 対して、閾値 `threshold_db`・最小スライス長 `min_ms` で自動スライスする。
    pub fn mad_auto_slice(&mut self, threshold_db: f64, min_ms: f64) -> Result<Vec<SliceId>> {
        let result = self.mad_auto_slice_inner(threshold_db, min_ms);
        self.finish_mad(result)
    }

    // ---- 選択 ----

    /// 選択スライスを設定する（履歴対象外）。
    pub fn select_mad_slice(&mut self, slice: Option<SliceId>) -> Result<()> {
        let result = self.mad.select_slice(slice);
        self.finish_mad(result)
    }

    /// 別名（[`DawState::select_mad_slice`] と同じ）。
    pub fn mad_select_slice(&mut self, slice: Option<SliceId>) -> Result<()> {
        self.select_mad_slice(slice)
    }

    /// 選択ステップを設定する（0..=15、履歴対象外）。
    pub fn select_mad_step(&mut self, step: usize) -> Result<()> {
        let result = self.mad.select_step(step);
        self.finish_mad(result)
    }

    /// 別名（[`DawState::select_mad_step`] と同じ）。
    pub fn mad_select_step(&mut self, step: usize) -> Result<()> {
        self.select_mad_step(step)
    }

    // ---- パッド・パターン・BPM ----

    /// パッドへスライスを割り当てる／解除する（Undo 対象）。
    pub fn assign_mad_pad(&mut self, pad: usize, slice: Option<SliceId>) -> Result<()> {
        let result = self.mad.assign_pad(pad, slice);
        self.finish_mad(result)
    }

    /// 別名（[`DawState::assign_mad_pad`] と同じ）。
    pub fn mad_assign_pad(&mut self, pad: usize, slice: Option<SliceId>) -> Result<()> {
        self.assign_mad_pad(pad, slice)
    }

    /// ステップの ON/OFF を切り替える（ON 時は選択スライスを補完）。
    pub fn toggle_mad_step(&mut self, step: usize, selected_slice: Option<SliceId>) -> Result<()> {
        let result = self.mad.toggle_step(step, selected_slice);
        self.finish_mad(result)
    }

    /// 別名（[`DawState::toggle_mad_step`] と同じ）。
    pub fn mad_toggle_step(&mut self, step: usize, selected_slice: Option<SliceId>) -> Result<()> {
        self.toggle_mad_step(step, selected_slice)
    }

    /// ステップの設定を更新する（Undo 対象）。
    pub fn update_mad_step(&mut self, step: usize, update: MadStepUpdate) -> Result<()> {
        let result = self.mad.update_step(step, update);
        self.finish_mad(result)
    }

    /// 別名（[`DawState::update_mad_step`] と同じ）。
    pub fn mad_update_step(&mut self, step: usize, update: MadStepUpdate) -> Result<()> {
        self.update_mad_step(step, update)
    }

    /// ステップのスライスを設定／クリアする（クリア時は OFF）。
    pub fn set_mad_step_slice(&mut self, step: usize, slice: Option<SliceId>) -> Result<()> {
        let result = self.mad.set_step_slice(step, slice);
        self.finish_mad(result)
    }

    /// 別名（[`DawState::set_mad_step_slice`] と同じ）。
    pub fn mad_set_step_slice(&mut self, step: usize, slice: Option<SliceId>) -> Result<()> {
        self.set_mad_step_slice(step, slice)
    }

    /// ステップの加算ピッチを設定する。
    pub fn set_mad_step_pitch(&mut self, step: usize, pitch: i8) -> Result<()> {
        let result = self.mad.set_step_pitch(step, pitch);
        self.finish_mad(result)
    }

    /// 別名（[`DawState::set_mad_step_pitch`] と同じ）。
    pub fn mad_set_step_pitch(&mut self, step: usize, pitch: i8) -> Result<()> {
        self.set_mad_step_pitch(step, pitch)
    }

    /// ステップのベロシティを設定する。
    pub fn set_mad_step_velocity(&mut self, step: usize, velocity: u8) -> Result<()> {
        let result = self.mad.set_step_velocity(step, velocity);
        self.finish_mad(result)
    }

    /// 別名（[`DawState::set_mad_step_velocity`] と同じ）。
    pub fn mad_set_step_velocity(&mut self, step: usize, velocity: u8) -> Result<()> {
        self.set_mad_step_velocity(step, velocity)
    }

    /// ステップの ON/OFF を明示設定する。
    pub fn set_mad_step_on(&mut self, step: usize, on: bool) -> Result<()> {
        let result = self.mad.set_step_on(step, on);
        self.finish_mad(result)
    }

    /// 全ステップを OFF にする（スライス参照は保持可、Undo 対象）。
    pub fn clear_mad_pattern(&mut self) -> Result<()> {
        let result = self.mad.clear_pattern();
        self.finish_mad(result)
    }

    /// 別名（[`DawState::clear_mad_pattern`] と同じ）。
    pub fn mad_clear_pattern(&mut self) -> Result<()> {
        self.clear_mad_pattern()
    }

    /// パターン BPM を設定する（20..=400、Undo 対象）。
    pub fn set_mad_bpm(&mut self, bpm: f64) -> Result<()> {
        let result = self.mad.set_bpm(bpm);
        self.finish_mad(result)
    }

    /// 別名（[`DawState::set_mad_bpm`] と同じ）。
    pub fn mad_set_bpm(&mut self, bpm: f64) -> Result<()> {
        self.set_mad_bpm(bpm)
    }

    // ---- Undo / Redo ----

    /// MAD 履歴を 1 操作 Undo する。
    pub fn mad_undo(&mut self) -> bool {
        let changed = self.mad.undo();
        if changed {
            self.last_error = None;
        }
        changed
    }

    /// MAD 履歴を 1 操作 Redo する。
    pub fn mad_redo(&mut self) -> bool {
        let changed = self.mad.redo();
        if changed {
            self.last_error = None;
        }
        changed
    }

    /// MAD の Undo 可否。
    pub fn mad_can_undo(&self) -> bool {
        self.mad.can_undo()
    }

    /// MAD の Redo 可否。
    pub fn mad_can_redo(&self) -> bool {
        self.mad.can_redo()
    }

    // ---- レンダリング・書出 ----

    /// スライス 1 件をプロジェクトサンプルレートのステレオへレンダリングする。
    pub fn mad_render_slice(&self, id: &SliceId) -> Result<kss_engine::AudioBuffer> {
        let media = self.editor.document().media_store();
        self.mad
            .render_slice(id, media, self.sample_rate())
            .map_err(err)
    }

    /// 現在のパターンを `loops` ループ分オフライン合成する（1..=64）。
    pub fn mad_render_pattern(&self, loops: u32) -> Result<kss_engine::AudioBuffer> {
        let media = self.editor.document().media_store();
        self.mad
            .render_pattern(loops, media, self.sample_rate())
            .map_err(err)
    }

    /// 現在のパターンを PCM16 WAV として原子的に書き出す。
    pub fn mad_export_wav(&self, loops: u32, path: &Path) -> Result<()> {
        let media = self.editor.document().media_store();
        self.mad
            .export_wav(loops, path, media, self.sample_rate())
            .map_err(err)
    }

    // ---- JSON 永続化 ----

    /// 現在の MAD 状態を `daw_settings.mad` の JSON 値へ変換する。
    pub fn mad_to_json(&self) -> Value {
        kss_mad::mad_to_json(&self.mad)
    }

    /// 現在の MAD 状態を整形済み JSON 文字列へ変換する。
    pub fn mad_to_json_string(&self) -> Result<String> {
        kss_mad::mad_to_json_string(&self.mad).map_err(err)
    }

    /// `daw_settings.mad` の JSON 値から MAD 状態を検証・復元する（原子的）。
    ///
    /// 検証に失敗した場合は現在の MAD 状態・履歴を保持し、エラーを返す。
    /// 成功時は履歴を空にする。
    pub fn mad_restore_from_json(&mut self, value: &Value) -> Result<()> {
        let result = self.mad_restore_from_json_inner(value);
        self.finish_mad(result)
    }

    /// `daw_settings.mad` の JSON 文字列から MAD 状態を検証・復元する（原子的）。
    pub fn mad_restore_from_json_str(&mut self, json: &str) -> Result<()> {
        let result = (|| -> kss_mad::Result<()> {
            let media = self.editor.document().media_store();
            let parsed = kss_mad::mad_from_json_str(json, media)?;
            self.mad.replace_with(parsed, media)
        })();
        self.finish_mad(result)
    }

    /// 検証済みの MAD 状態で置き換える（プロジェクト読込用、履歴は空）。
    /// 検証失敗時は現在の状態を保持する。
    pub fn replace_mad_state(&mut self, mad: MadState) -> Result<()> {
        let result = {
            let media = self.editor.document().media_store();
            self.mad.replace_with(mad, media)
        };
        self.finish_mad(result)
    }

    // ---- 波形ピーク・検出範囲（読み取り専用） ----

    /// メディア原本をデコードして、波形表示用のピーク列を返す。
    pub fn mad_source_peaks(&self, media_id: MediaId, columns: usize) -> Result<Vec<MadPeak>> {
        let source = self.decode_mad_media(media_id).map_err(err)?;
        Ok(compute_source_peaks(&source, columns))
    }

    /// メディア原本の無音区間検出結果（自動スライスのプレビュー用）を返す。
    /// 状態は変更しない。
    pub fn mad_source_ranges(
        &self,
        media_id: MediaId,
        threshold_db: f64,
        min_ms: f64,
    ) -> Result<Vec<FrameRange>> {
        let params = silence_params(threshold_db, min_ms).map_err(err)?;
        self.mad_source_ranges_with_params(media_id, &params)
    }

    /// 任意の [`SilenceDetectParams`] でメディア原本の有音範囲を検出する（読み取り専用）。
    pub fn mad_source_ranges_with_params(
        &self,
        media_id: MediaId,
        params: &SilenceDetectParams,
    ) -> Result<Vec<FrameRange>> {
        params.validate().map_err(err)?;
        let source = self.decode_mad_media(media_id).map_err(err)?;
        Ok(kss_mad::detect_silent_ranges(&source, params))
    }
}
