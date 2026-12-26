//! Retro ステップ／パターン入力（16 ステップグリッド）。
//!
//! 各ステップは ON/OFF・ノート番号・ベロシティを持つ。編集は
//! スナップショット方式の Undo/Redo 対象で、再生時はループ MIDI
//! イベント列（[`StepPattern::to_midi_events`]）とライブ試聴用
//! スケジュール（[`StepPattern::to_live_schedule`]）へ変換できる。

use kss_core::SamplePos;
use kss_engine::{MidiEvent, MidiEventKind};

/// パターンのステップ数（16 分音符 × 1 小節）。
pub const PATTERN_STEPS: usize = 16;

/// パターン 1 ステップ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PatternStep {
    /// 発音するステップか。
    pub on: bool,
    /// MIDI ノート番号（0..=127）。
    pub note: u8,
    /// ベロシティ（1..=127）。
    pub velocity: u8,
}

impl Default for PatternStep {
    fn default() -> Self {
        Self {
            on: false,
            note: 60,
            velocity: 100,
        }
    }
}

/// ライブ試聴スケジュール 1 件（オフセットフレーム起点）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PatternLiveEvent {
    /// スケジュール起点からの遅延フレーム数。
    pub offset_frames: u32,
    /// MIDI ノート番号。
    pub note: u8,
    /// ベロシティ（0 = ノートオフ）。
    pub velocity: u8,
}

/// 16 ステップパターン本体（Undo/Redo スナップショット付き）。
#[derive(Debug, Clone, PartialEq)]
pub struct StepPattern {
    steps: [PatternStep; PATTERN_STEPS],
    /// テンポ（BPM）。16 分音符ステップ長からサンプル位置を決める。
    bpm: f64,
    undo_stack: Vec<[PatternStep; PATTERN_STEPS]>,
    redo_stack: Vec<[PatternStep; PATTERN_STEPS]>,
}

impl Default for StepPattern {
    fn default() -> Self {
        Self::new()
    }
}

impl StepPattern {
    /// 空パターン（全ステップ OFF、120 BPM）で作る。
    pub fn new() -> Self {
        Self {
            steps: [PatternStep::default(); PATTERN_STEPS],
            bpm: 120.0,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    /// ステップ一覧。
    pub fn steps(&self) -> &[PatternStep; PATTERN_STEPS] {
        &self.steps
    }

    /// ステップ 1 件（範囲外は `None`）。
    pub fn step(&self, index: usize) -> Option<PatternStep> {
        self.steps.get(index).copied()
    }

    /// テンポ（BPM）。
    pub fn bpm(&self) -> f64 {
        self.bpm
    }

    /// テンポを設定する（20..=400 BPM に制限。Undo 対象外の再生設定）。
    pub fn set_bpm(&mut self, bpm: f64) {
        if bpm.is_finite() {
            self.bpm = bpm.clamp(20.0, 400.0);
        }
    }

    /// 1 ステップのサンプル長（16 分音符）。
    pub fn step_samples(&self, sample_rate: u32) -> u64 {
        let sr = sample_rate.max(1) as f64;
        let bpm = if self.bpm.is_finite() && self.bpm > 0.0 {
            self.bpm
        } else {
            120.0
        };
        ((sr * 60.0 / bpm / 4.0).round() as u64).max(1)
    }

    /// 1 ループ（16 ステップ）のサンプル長。
    pub fn loop_samples(&self, sample_rate: u32) -> u64 {
        self.step_samples(sample_rate) * PATTERN_STEPS as u64
    }

    fn snapshot(&mut self) {
        self.undo_stack.push(self.steps);
        if self.undo_stack.len() > 128 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    fn check(index: usize) -> Result<(), String> {
        if index >= PATTERN_STEPS {
            return Err(format!("pattern step index {index} out of range (0..16)"));
        }
        Ok(())
    }

    /// ステップの ON/OFF を反転する（Undo 対象）。新しい状態を返す。
    pub fn toggle(&mut self, index: usize) -> Result<bool, String> {
        Self::check(index)?;
        self.snapshot();
        self.steps[index].on = !self.steps[index].on;
        Ok(self.steps[index].on)
    }

    /// ステップの ON/OFF を設定する（Undo 対象）。
    pub fn set_on(&mut self, index: usize, on: bool) -> Result<(), String> {
        Self::check(index)?;
        self.snapshot();
        self.steps[index].on = on;
        Ok(())
    }

    /// ステップのノート番号を設定する（Undo 対象）。
    pub fn set_note(&mut self, index: usize, note: u8) -> Result<(), String> {
        Self::check(index)?;
        if note > 127 {
            return Err(format!("MIDI note out of range: {note}"));
        }
        self.snapshot();
        self.steps[index].note = note;
        Ok(())
    }

    /// ステップのベロシティを設定する（Undo 対象、1..=127）。
    pub fn set_velocity(&mut self, index: usize, velocity: u8) -> Result<(), String> {
        Self::check(index)?;
        if velocity == 0 || velocity > 127 {
            return Err(format!("velocity out of range (1..=127): {velocity}"));
        }
        self.snapshot();
        self.steps[index].velocity = velocity;
        Ok(())
    }

    /// 全ステップを OFF にする（Undo 対象）。
    pub fn clear(&mut self) {
        self.snapshot();
        for s in &mut self.steps {
            s.on = false;
        }
    }

    /// Undo できるか。
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Redo できるか。
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Undo する（できなければ `false`）。
    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        self.redo_stack.push(self.steps);
        self.steps = prev;
        true
    }

    /// Redo する（できなければ `false`）。
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        self.undo_stack.push(self.steps);
        self.steps = next;
        true
    }

    /// プロジェクト復元用に内容を差し替える（履歴は空に戻る）。
    pub fn restore(&mut self, steps: [PatternStep; PATTERN_STEPS], bpm: f64) {
        self.steps = steps;
        if bpm.is_finite() && bpm > 0.0 {
            self.bpm = bpm.clamp(20.0, 400.0);
        }
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    /// ON ステップの数。
    pub fn active_count(&self) -> usize {
        self.steps.iter().filter(|s| s.on).count()
    }

    /// パターンをループ MIDI イベント列へ変換する。
    ///
    /// 各ステップは音長 `gate`（ステップ長に対する割合、既定 0.9）で
    /// ノートオンし、ステップ末尾前にノートオフする。ループ境界では
    /// 前ループのノートオフが次ループのノートオンより先に並ぶ。
    pub fn to_midi_events(&self, sample_rate: u32, loops: usize, gate: f64) -> Vec<MidiEvent> {
        let step_len = self.step_samples(sample_rate) as i64;
        let gate_len = ((step_len as f64 * gate.clamp(0.05, 1.0)).round() as i64).max(1);
        let mut events = Vec::new();
        for lp in 0..loops.max(1) {
            let base = lp as i64 * step_len * PATTERN_STEPS as i64;
            for (i, step) in self.steps.iter().enumerate() {
                if !step.on {
                    continue;
                }
                let on_at = base + i as i64 * step_len;
                events.push(MidiEvent {
                    sample: SamplePos(on_at),
                    kind: MidiEventKind::NoteOn {
                        note: step.note,
                        velocity: step.velocity,
                    },
                });
                events.push(MidiEvent {
                    sample: SamplePos((on_at + gate_len).min(base + (i as i64 + 1) * step_len)),
                    kind: MidiEventKind::NoteOff { note: step.note },
                });
            }
        }
        events.sort_by_key(|e| {
            let order = match e.kind {
                MidiEventKind::NoteOff { .. } => 0u8,
                MidiEventKind::NoteOn { .. } => 1u8,
            };
            (e.sample.get(), order)
        });
        events
    }

    /// ライブ試聴（`LiveHandle`）へそのまま投入できるスケジュールへ変換する。
    ///
    /// `velocity == 0` のエントリがノートオフ。オフセットは
    /// `start_offset_frames` 起点で、`loops` ループ分を並べる。
    pub fn to_live_schedule(
        &self,
        sample_rate: u32,
        loops: usize,
        gate: f64,
        start_offset_frames: u32,
    ) -> Vec<PatternLiveEvent> {
        let step_len = self.step_samples(sample_rate);
        let gate_len = ((step_len as f64 * gate.clamp(0.05, 1.0)).round() as u64).max(1);
        let mut out = Vec::new();
        for lp in 0..loops.max(1) as u64 {
            let base = start_offset_frames as u64 + lp * step_len * PATTERN_STEPS as u64;
            for (i, step) in self.steps.iter().enumerate() {
                if !step.on {
                    continue;
                }
                let on_at = base + i as u64 * step_len;
                out.push(PatternLiveEvent {
                    offset_frames: u32::try_from(on_at).unwrap_or(u32::MAX),
                    note: step.note,
                    velocity: step.velocity,
                });
                let off_at = (on_at + gate_len).min(base + (i as u64 + 1) * step_len);
                out.push(PatternLiveEvent {
                    offset_frames: u32::try_from(off_at).unwrap_or(u32::MAX),
                    note: step.note,
                    velocity: 0,
                });
            }
        }
        out.sort_by_key(|e| (e.offset_frames, e.velocity == 0));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_set_and_undo_redo() {
        let mut p = StepPattern::new();
        assert!(p.toggle(0).unwrap());
        p.set_note(0, 62).unwrap();
        p.set_velocity(0, 90).unwrap();
        assert_eq!(p.step(0).unwrap().note, 62);
        assert!(p.undo());
        assert_eq!(p.step(0).unwrap().velocity, 100);
        assert!(p.undo());
        assert_eq!(p.step(0).unwrap().note, 60);
        assert!(p.redo());
        assert_eq!(p.step(0).unwrap().note, 62);
        assert!(p.toggle(16).is_err());
        assert!(p.set_note(0, 200).is_err());
        assert!(p.set_velocity(0, 0).is_err());
    }

    #[test]
    fn midi_events_loop_and_live_schedule() {
        let mut p = StepPattern::new();
        p.toggle(0).unwrap();
        p.toggle(4).unwrap();
        let step_len = p.step_samples(48_000);
        assert_eq!(step_len, 6_000); // 120BPM 16分 @48k = 0.125s
        let events = p.to_midi_events(48_000, 2, 0.9);
        assert_eq!(events.len(), 8); // 2 steps x 2 loops x on/off
        assert!(matches!(
            events[0].kind,
            MidiEventKind::NoteOn { note: 60, .. }
        ));
        let live = p.to_live_schedule(48_000, 1, 0.9, 100);
        assert_eq!(live.len(), 4);
        assert_eq!(live[0].offset_frames, 100);
        assert_eq!(live[0].velocity, 100);
        assert_eq!(live[1].velocity, 0);
    }
}
