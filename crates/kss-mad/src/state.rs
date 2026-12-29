//! 音MAD 状態とコマンド的操作（Undo/Redo）。
//!
//! すべての編集は 1 操作 = 1 履歴で行い、履歴は最大 128 件。検証に失敗した操作は
//! 履歴へ積まず状態も変更しない。選択（選択スライス／選択ステップ）は履歴対象外。

use kss_core::{MediaId, MediaStore};
use kss_engine::AudioBuffer;

use crate::audio::{self, FrameRange, SilenceDetectParams};
use crate::error::{MadError, Result};
use crate::model::{
    MAD_BPM_MAX, MAD_BPM_MIN, MAD_PADS, MAD_PATTERN_STEPS, MAD_VELOCITY_MAX, MAD_VELOCITY_MIN,
    MadPattern, MadSlice, MadSliceUpdate, MadStep, MadStepUpdate, SliceId, numbered_name,
    validate_pattern, validate_slice, validate_slice_id, validate_state, validate_step,
};

/// 履歴の最大件数。
pub const MAD_HISTORY_LIMIT: usize = 128;

#[derive(Debug, Clone)]
struct Snapshot {
    slices: Vec<MadSlice>,
    pads: [Option<SliceId>; MAD_PADS],
    bpm: f64,
    steps: [MadStep; MAD_PATTERN_STEPS],
}

impl Snapshot {
    fn from_state(state: &MadState) -> Self {
        Snapshot {
            slices: state.slices.clone(),
            pads: state.pads.clone(),
            bpm: state.pattern.bpm,
            steps: state.pattern.steps.clone(),
        }
    }
}

/// 音MAD の編集状態。
#[derive(Debug, Clone)]
pub struct MadState {
    /// スライス一覧（表示順）。
    pub slices: Vec<MadSlice>,
    /// 8 パッドの割当。
    pub pads: [Option<SliceId>; MAD_PADS],
    /// 16 ステップパターン。
    pub pattern: MadPattern,
    /// 選択中スライス（表示用・履歴対象外）。
    pub selected_slice: Option<SliceId>,
    undo_stack: Vec<Snapshot>,
    redo_stack: Vec<Snapshot>,
}

impl Default for MadState {
    fn default() -> Self {
        MadState {
            slices: Vec::new(),
            pads: std::array::from_fn(|_| None),
            pattern: MadPattern::default(),
            selected_slice: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }
}

impl PartialEq for MadState {
    fn eq(&self, other: &Self) -> bool {
        self.slices == other.slices
            && self.pads == other.pads
            && self.pattern == other.pattern
            && self.selected_slice == other.selected_slice
    }
}

impl MadState {
    /// 空の既定状態（スライス 0、パッド 8 個 null、BPM 120、16 ステップ OFF）。
    pub fn new() -> Self {
        Self::default()
    }

    /// 検証済みの構成要素から状態を作る（JSON 読込用、履歴は空）。
    pub(crate) fn from_parts(
        slices: Vec<MadSlice>,
        pads: [Option<SliceId>; MAD_PADS],
        pattern: MadPattern,
    ) -> Self {
        MadState {
            slices,
            pads,
            pattern,
            selected_slice: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    /// 履歴を空にする（プロジェクト読込後など）。
    pub fn clear_history(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    /// イベント履歴（Undo）の件数。
    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    /// イベント履歴（Redo）の件数。
    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    /// Undo 可能か。
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Redo 可能か。
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    fn record_history(&mut self) {
        if self.undo_stack.len() >= MAD_HISTORY_LIMIT {
            let excess = self.undo_stack.len() + 1 - MAD_HISTORY_LIMIT;
            self.undo_stack.drain(..excess);
        }
        self.undo_stack.push(Snapshot::from_state(self));
        self.redo_stack.clear();
    }

    fn apply_snapshot(&mut self, snapshot: Snapshot) {
        self.slices = snapshot.slices;
        self.pads = snapshot.pads;
        self.pattern.bpm = snapshot.bpm;
        self.pattern.steps = snapshot.steps;
        if let Some(selected) = &self.selected_slice
            && !self.slices.iter().any(|s| &s.id == selected)
        {
            self.selected_slice = None;
        }
    }

    /// スライスを ID で探す。
    pub fn slice(&self, id: &SliceId) -> Option<&MadSlice> {
        self.slices.iter().find(|s| &s.id == id)
    }

    /// スライスを一覧から探す（可変参照。内部テスト・低レベル操作用）。
    pub fn slice_mut(&mut self, id: &SliceId) -> Option<&mut MadSlice> {
        self.slices.iter_mut().find(|s| &s.id == id)
    }

    /// 次の未使用 `s<N>` ID を作る。
    pub fn next_slice_id(&self) -> SliceId {
        let mut next = 1usize;
        for slice in &self.slices {
            if let Some(rest) = slice.id.0.strip_prefix('s')
                && let Ok(n) = rest.parse::<usize>()
            {
                next = next.max(n.saturating_add(1));
            }
        }
        loop {
            let candidate = format!("s{next}");
            if !self.slices.iter().any(|s| s.id.0 == candidate) {
                return SliceId(candidate);
            }
            next += 1;
        }
    }

    /// 状態全体を検証する。
    pub fn validate(&self, media: &MediaStore) -> Result<()> {
        validate_state(self, media)
    }

    /// スライスを追加する（ID 重複・値域・メディア参照を検証）。
    pub fn add_slice(&mut self, slice: MadSlice, media: &MediaStore) -> Result<()> {
        self.add_slice_impl(slice, media, true)
    }

    fn add_slice_impl(&mut self, slice: MadSlice, media: &MediaStore, history: bool) -> Result<()> {
        validate_slice(&slice, media)?;
        if self.slices.iter().any(|s| s.id == slice.id) {
            return Err(MadError::DuplicateId(slice.id.to_string()));
        }
        if history {
            self.record_history();
        }
        self.slices.push(slice);
        Ok(())
    }

    /// スライスを更新する（名前・範囲・各パラメータ）。
    pub fn update_slice(
        &mut self,
        id: &SliceId,
        update: MadSliceUpdate,
        media: &MediaStore,
    ) -> Result<()> {
        let index = self
            .slices
            .iter()
            .position(|s| &s.id == id)
            .ok_or_else(|| MadError::SliceNotFound(id.to_string()))?;
        let old = self.slices[index].clone();
        let mut candidate = old.clone();
        if let Some(name) = update.name {
            candidate.name = name;
        }
        if let Some(start) = update.start {
            candidate.start = start;
        }
        if let Some(end) = update.end {
            candidate.end = end;
        }
        if let Some(pitch) = update.pitch {
            candidate.pitch = pitch;
        }
        if let Some(stretch) = update.stretch {
            candidate.stretch = stretch;
        }
        if let Some(reverse) = update.reverse {
            candidate.reverse = reverse;
        }
        if let Some(gain_db) = update.gain_db {
            candidate.gain_db = gain_db;
        }
        if let Some(fade_in) = update.fade_in {
            candidate.fade_in = fade_in;
        }
        if let Some(fade_out) = update.fade_out {
            candidate.fade_out = fade_out;
        }
        if let Some(normalize) = update.normalize {
            candidate.normalize = normalize;
        }
        validate_slice(&candidate, media)?;
        if candidate == old {
            return Ok(());
        }
        self.record_history();
        self.slices[index] = candidate;
        Ok(())
    }

    /// スライスを削除し、参照するパッドを null、ステップの slice を null にして
    /// ON なら OFF へ同時に変更する（1 つの Undo で完全復元）。
    pub fn delete_slice(&mut self, id: &SliceId) -> Result<()> {
        let index = self
            .slices
            .iter()
            .position(|s| &s.id == id)
            .ok_or_else(|| MadError::SliceNotFound(id.to_string()))?;
        self.record_history();
        self.slices.remove(index);
        for pad in &mut self.pads {
            if pad.as_ref() == Some(id) {
                *pad = None;
            }
        }
        for step in &mut self.pattern.steps {
            if step.slice.as_ref() == Some(id) {
                step.slice = None;
                step.on = false;
            }
        }
        if self.selected_slice.as_ref() == Some(id) {
            self.selected_slice = None;
        }
        Ok(())
    }

    /// スライスの別名。
    pub fn remove_slice(&mut self, id: &SliceId) -> Result<()> {
        self.delete_slice(id)
    }

    /// スライスをフレーム `at` で 2 つに分割する（1 履歴）。後半へ新しい ID を割り当てる。
    pub fn split_slice(&mut self, id: &SliceId, at: u64) -> Result<SliceId> {
        let index = self
            .slices
            .iter()
            .position(|s| &s.id == id)
            .ok_or_else(|| MadError::SliceNotFound(id.to_string()))?;
        let original = self.slices[index].clone();
        if at <= original.start || at >= original.end {
            return Err(MadError::InvalidInput(format!(
                "split frame {at} must satisfy start < at < end ({}..{})",
                original.start, original.end
            )));
        }
        let new_id = self.next_slice_id();
        validate_slice_id(&new_id.0)?;
        let mut first = original.clone();
        first.end = at;
        let mut second = original;
        second.id = new_id.clone();
        second.name = numbered_name(&second.name, 2);
        second.start = at;
        self.record_history();
        self.slices[index] = first;
        self.slices.push(second);
        Ok(new_id)
    }

    /// 検出済みの範囲群を 1 操作（1 履歴）で新しいスライスとして追加する。
    ///
    /// 名前は元メディア名＋連番、パラメータは既定値。範囲が空、または範囲・
    /// メディアが不正なら状態を変更しない。
    pub fn auto_slice_ranges(
        &mut self,
        media: &MediaStore,
        media_id: MediaId,
        ranges: &[FrameRange],
    ) -> Result<Vec<SliceId>> {
        let record = media
            .get(media_id)
            .ok_or(MadError::MediaNotFound(media_id))?;
        if ranges.is_empty() {
            return Err(MadError::InvalidInput(
                "no non-silent ranges found for auto slice".into(),
            ));
        }
        let base_name = record.original_name().to_string();
        let mut candidates = Vec::with_capacity(ranges.len());
        let mut used_ids: Vec<SliceId> = self.slices.iter().map(|s| s.id.clone()).collect();
        for (index, range) in ranges.iter().enumerate() {
            if range.start >= range.end {
                return Err(MadError::InvalidInput(format!(
                    "auto slice range must satisfy start < end, got {}..{}",
                    range.start, range.end
                )));
            }
            if let Some(frame_count) = record.frame_count()
                && range.end > frame_count
            {
                return Err(MadError::InvalidInput(format!(
                    "auto slice end {} exceeds media frame count {frame_count}",
                    range.end
                )));
            }
            let mut next = 1usize;
            for existing in &used_ids {
                if let Some(rest) = existing.0.strip_prefix('s')
                    && let Ok(n) = rest.parse::<usize>()
                {
                    next = next.max(n.saturating_add(1));
                }
            }
            let id = loop {
                let candidate = SliceId(format!("s{next}"));
                if !used_ids.contains(&candidate) {
                    break candidate;
                }
                next += 1;
            };
            let slice = MadSlice::new(
                id.0.clone(),
                numbered_name(&base_name, index + 1),
                media_id,
                range.start,
                range.end,
            );
            validate_slice(&slice, media)?;
            used_ids.push(id.clone());
            candidates.push((id, slice));
        }
        self.record_history();
        let mut ids = Vec::with_capacity(candidates.len());
        for (id, slice) in candidates {
            self.slices.push(slice);
            ids.push(id);
        }
        Ok(ids)
    }

    /// デコード済みネイティブ PCM から無音区間を検出し、1 履歴でスライス追加する。
    pub fn auto_slice_media(
        &mut self,
        media: &MediaStore,
        media_id: MediaId,
        source: &AudioBuffer,
        params: SilenceDetectParams,
    ) -> Result<Vec<SliceId>> {
        params.validate()?;
        let ranges = audio::detect_silent_ranges(source, &params);
        if ranges.is_empty() {
            return Err(MadError::InvalidInput(
                "no non-silent ranges found for auto slice".into(),
            ));
        }
        self.auto_slice_ranges(media, media_id, &ranges)
    }

    /// パッドへスライスを割り当てる／解除する（`None` で解除）。
    pub fn assign_pad(&mut self, pad: usize, slice: Option<SliceId>) -> Result<()> {
        if pad >= MAD_PADS {
            return Err(MadError::InvalidInput(format!(
                "pad index must be in 0..={}, got {pad}",
                MAD_PADS - 1
            )));
        }
        if let Some(id) = &slice
            && !self.slices.iter().any(|s| &s.id == id)
        {
            return Err(MadError::SliceNotFound(id.to_string()));
        }
        if self.pads[pad] == slice {
            return Ok(());
        }
        self.record_history();
        self.pads[pad] = slice;
        Ok(())
    }

    /// ステップの ON/OFF を切り替える。ON にする際にスライス未設定なら
    /// `selected_slice` を割り当てる（どちらも無ければ失敗し状態不変）。
    pub fn toggle_step(&mut self, step: usize, selected_slice: Option<SliceId>) -> Result<()> {
        if step >= MAD_PATTERN_STEPS {
            return Err(MadError::InvalidInput(format!(
                "step index must be in 0..={}, got {step}",
                MAD_PATTERN_STEPS - 1
            )));
        }
        let old = self.pattern.steps[step].clone();
        let mut candidate = old.clone();
        if old.on {
            candidate.on = false;
        } else {
            let slice = match &old.slice {
                Some(id) if self.slices.iter().any(|s| &s.id == id) => Some(id.clone()),
                _ => selected_slice.or_else(|| self.selected_slice.clone()),
            };
            let slice = slice.ok_or_else(|| {
                MadError::InvalidInput(format!(
                    "step {step} has no slice; load audio or select a slice first"
                ))
            })?;
            if !self.slices.iter().any(|s| s.id == slice) {
                return Err(MadError::SliceNotFound(slice.to_string()));
            }
            candidate.on = true;
            candidate.slice = Some(slice);
        }
        validate_step(&candidate, step, &self.slices)?;
        if candidate == old {
            return Ok(());
        }
        self.record_history();
        self.pattern.steps[step] = candidate;
        Ok(())
    }

    /// ステップの設定を更新する。
    pub fn update_step(&mut self, step: usize, update: MadStepUpdate) -> Result<()> {
        if step >= MAD_PATTERN_STEPS {
            return Err(MadError::InvalidInput(format!(
                "step index must be in 0..={}, got {step}",
                MAD_PATTERN_STEPS - 1
            )));
        }
        let old = self.pattern.steps[step].clone();
        let mut candidate = old.clone();
        if let Some(on) = update.on {
            candidate.on = on;
        }
        if let Some(slice) = update.slice {
            match slice {
                Some(id) => {
                    if !self.slices.iter().any(|s| s.id == id) {
                        return Err(MadError::SliceNotFound(id.to_string()));
                    }
                    candidate.slice = Some(id);
                }
                None => {
                    candidate.slice = None;
                    candidate.on = false;
                }
            }
        }
        if let Some(pitch) = update.pitch {
            candidate.pitch = pitch;
        }
        if let Some(velocity) = update.velocity {
            candidate.velocity = velocity;
        }
        validate_step(&candidate, step, &self.slices)?;
        if candidate == old {
            return Ok(());
        }
        self.record_history();
        self.pattern.steps[step] = candidate;
        Ok(())
    }

    /// ステップのスライスを設定／クリアする（クリア時は OFF になる）。
    pub fn set_step_slice(&mut self, step: usize, slice: Option<SliceId>) -> Result<()> {
        self.update_step(
            step,
            MadStepUpdate {
                slice: Some(slice),
                ..Default::default()
            },
        )
    }

    /// ステップの加算ピッチを設定する（-24..=24）。
    pub fn set_step_pitch(&mut self, step: usize, pitch: i8) -> Result<()> {
        self.update_step(
            step,
            MadStepUpdate {
                pitch: Some(pitch),
                ..Default::default()
            },
        )
    }

    /// ステップのベロシティを設定する（1..=127）。
    pub fn set_step_velocity(&mut self, step: usize, velocity: u8) -> Result<()> {
        if !(MAD_VELOCITY_MIN..=MAD_VELOCITY_MAX).contains(&velocity) {
            return Err(MadError::InvalidInput(format!(
                "velocity must be in {MAD_VELOCITY_MIN}..={MAD_VELOCITY_MAX}, got {velocity}"
            )));
        }
        self.update_step(
            step,
            MadStepUpdate {
                velocity: Some(velocity),
                ..Default::default()
            },
        )
    }

    /// ステップを有効化／無効化する。
    pub fn set_step_on(&mut self, step: usize, on: bool) -> Result<()> {
        self.update_step(
            step,
            MadStepUpdate {
                on: Some(on),
                ..Default::default()
            },
        )
    }

    /// パターン BPM を設定する（20..=400）。
    pub fn set_bpm(&mut self, bpm: f64) -> Result<()> {
        if !bpm.is_finite() || !(MAD_BPM_MIN..=MAD_BPM_MAX).contains(&bpm) {
            return Err(MadError::InvalidInput(format!(
                "bpm must be finite and in {MAD_BPM_MIN}..={MAD_BPM_MAX}, got {bpm}"
            )));
        }
        if self.pattern.bpm == bpm {
            return Ok(());
        }
        self.record_history();
        self.pattern.bpm = bpm;
        Ok(())
    }

    /// 全ステップを OFF にする（スライス参照は保持可）。
    pub fn clear_pattern(&mut self) -> Result<()> {
        if self.pattern.steps.iter().all(|s| !s.on) {
            return Ok(());
        }
        let mut steps = self.pattern.steps.clone();
        for step in &mut steps {
            step.on = false;
        }
        validate_pattern(
            &MadPattern {
                bpm: self.pattern.bpm,
                selected_step: self.pattern.selected_step,
                steps: steps.clone(),
            },
            &self.slices,
        )?;
        self.record_history();
        self.pattern.steps = steps;
        Ok(())
    }

    /// 選択スライスを設定する（履歴対象外）。`Some` は存在するスライスを要求する。
    pub fn select_slice(&mut self, slice: Option<SliceId>) -> Result<()> {
        if let Some(id) = &slice
            && !self.slices.iter().any(|s| &s.id == id)
        {
            return Err(MadError::SliceNotFound(id.to_string()));
        }
        self.selected_slice = slice;
        Ok(())
    }

    /// 選択ステップを設定する（0..=15、履歴対象外）。
    pub fn select_step(&mut self, step: usize) -> Result<()> {
        if step >= MAD_PATTERN_STEPS {
            return Err(MadError::InvalidInput(format!(
                "step index must be in 0..={}, got {step}",
                MAD_PATTERN_STEPS - 1
            )));
        }
        self.pattern.selected_step = step;
        Ok(())
    }

    /// 1 操作分 Undo する。成功時は `true`。
    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.undo_stack.pop() else {
            return false;
        };
        let current = Snapshot::from_state(self);
        if self.redo_stack.len() >= MAD_HISTORY_LIMIT {
            self.redo_stack.remove(0);
        }
        self.redo_stack.push(current);
        self.apply_snapshot(previous);
        true
    }

    /// 1 操作分 Redo する。成功時は `true`。
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        let current = Snapshot::from_state(self);
        if self.undo_stack.len() >= MAD_HISTORY_LIMIT {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(current);
        self.apply_snapshot(next);
        true
    }

    /// `undo` の別名。
    pub fn mad_undo(&mut self) -> bool {
        self.undo()
    }

    /// `redo` の別名。
    pub fn mad_redo(&mut self) -> bool {
        self.redo()
    }

    /// プロジェクト読込用: 検証済み状態で置き換え、履歴を空にする。
    pub fn replace_with(&mut self, mut other: MadState, media: &MediaStore) -> Result<()> {
        validate_state(&other, media)?;
        other.clear_history();
        *self = other;
        Ok(())
    }

    /// スライスのレンダリングに使うメディアを取得して検証する。
    pub fn render_slice(
        &self,
        id: &SliceId,
        media: &MediaStore,
        project_sample_rate: u32,
    ) -> Result<AudioBuffer> {
        crate::render::render_slice(self, media, id, project_sample_rate)
    }

    /// パターンをオフライン合成する（`loops` は 1..=64）。
    pub fn render_pattern(
        &self,
        loops: u32,
        media: &MediaStore,
        project_sample_rate: u32,
    ) -> Result<AudioBuffer> {
        crate::render::render_pattern(self, media, loops, project_sample_rate)
    }

    /// パターンを PCM16 WAV として原子的に書き出す。
    pub fn export_wav(
        &self,
        loops: u32,
        path: &std::path::Path,
        media: &MediaStore,
        project_sample_rate: u32,
    ) -> Result<()> {
        crate::render::export_pattern_wav(self, media, path, loops, project_sample_rate)
    }
}
