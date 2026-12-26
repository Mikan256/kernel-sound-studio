//! サンプル位置を正とするトランスポート。ループ境界もサンプル単位で扱う。

use kss_core::SamplePos;

use crate::error::{EngineError, Result};

/// サンプル正確な再生位置とループ範囲を持つトランスポート。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transport {
    position: SamplePos,
    playing: bool,
    loop_range: Option<(SamplePos, SamplePos)>,
}

impl Default for Transport {
    fn default() -> Self {
        Self::new()
    }
}

impl Transport {
    /// 位置 0・停止状態で作る。
    pub fn new() -> Self {
        Self {
            position: SamplePos::ZERO,
            playing: false,
            loop_range: None,
        }
    }

    /// 現在位置（サンプル）。
    pub fn position(&self) -> SamplePos {
        self.position
    }

    /// 再生中か。
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    /// 再生を開始する。
    pub fn play(&mut self) {
        self.playing = true;
    }

    /// 再生を停止する（位置は保持）。
    pub fn stop(&mut self) {
        self.playing = false;
    }

    /// 位置を移動する。
    pub fn seek(&mut self, position: SamplePos) {
        self.position = position;
    }

    /// 現在のループ範囲。
    pub fn loop_range(&self) -> Option<(SamplePos, SamplePos)> {
        self.loop_range
    }

    /// ループ範囲を設定する。`end` は `start` より大きいこと。
    #[allow(clippy::collapsible_if)]
    pub fn set_loop(&mut self, range: Option<(SamplePos, SamplePos)>) -> Result<()> {
        if let Some((start, end)) = range {
            if end <= start {
                return Err(EngineError::InvalidInput(format!(
                    "loop end {} must be greater than start {}",
                    end.get(),
                    start.get()
                )));
            }
        }
        self.loop_range = range;
        Ok(())
    }

    /// 次に処理できる区間 `(開始位置, フレーム数)` を返す。消費は [`Self::consume`] で行う。
    ///
    /// 再生中で `max_frames > 0` のときのみ `Some` を返す。ループ範囲がある場合は
    /// 範囲終端を跨がないよう区間を分割し、終端に達していれば先頭へ巻き戻す。
    pub fn next_span(&mut self, max_frames: u64) -> Option<(SamplePos, u64)> {
        if !self.playing || max_frames == 0 {
            return None;
        }
        if let Some((loop_start, loop_end)) = self.loop_range {
            let len = loop_end.get() - loop_start.get();
            if self.position.get() >= loop_end.get() {
                let offset = (self.position.get() - loop_start.get()).rem_euclid(len);
                self.position = SamplePos(loop_start.get() + offset);
            }
            if self.position.get() < loop_end.get() {
                let available = (loop_end.get() - self.position.get()) as u64;
                return Some((self.position, max_frames.min(available.max(1))));
            }
        }
        Some((self.position, max_frames))
    }

    /// `frames` フレーム進めた位置へ更新する。ループ範囲内なら折り返す。
    pub fn consume(&mut self, frames: u64) {
        let next = self.position.get().saturating_add(frames as i64);
        self.position = if let Some((loop_start, loop_end)) = self.loop_range {
            let len = loop_end.get() - loop_start.get();
            if next >= loop_end.get() {
                SamplePos(loop_start.get() + (next - loop_start.get()) % len)
            } else {
                SamplePos(next)
            }
        } else {
            SamplePos(next)
        };
    }

    /// 再生中なら `frames` 進めて新しい位置を返す（停止中は位置を変えない）。
    pub fn advance(&mut self, frames: u64) -> SamplePos {
        if self.playing {
            self.consume(frames);
        }
        self.position
    }
}
