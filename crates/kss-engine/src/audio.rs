//! インターリーブ形式の PCM 音声バッファ。

use crate::error::{EngineError, Result};

/// サンプルレート・チャンネル数・インターリーブ f32 サンプル列を持つ音声バッファ。
///
/// エンジン内の受け渡しはすべてこの型（またはその `samples()` スライス）を使い、
/// オフラインレンダとバッファ再生で同じ混合処理を通す。
#[derive(Debug, Clone, PartialEq)]
pub struct AudioBuffer {
    sample_rate: u32,
    channels: u16,
    samples: Vec<f32>,
}

impl AudioBuffer {
    /// 無音バッファをフレーム数指定で作る。
    pub fn new(sample_rate: u32, channels: u16, frames: usize) -> Result<Self> {
        if sample_rate == 0 {
            return Err(EngineError::InvalidInput(
                "sample rate must be positive".into(),
            ));
        }
        if channels == 0 {
            return Err(EngineError::InvalidInput(
                "channels must be positive".into(),
            ));
        }
        let len = frames
            .checked_mul(channels as usize)
            .ok_or_else(|| EngineError::InvalidInput("buffer size overflow".into()))?;
        Ok(Self {
            sample_rate,
            channels,
            samples: vec![0.0; len],
        })
    }

    /// 既存のインターリーブサンプル列から作る。
    pub fn from_samples(sample_rate: u32, channels: u16, samples: Vec<f32>) -> Result<Self> {
        if sample_rate == 0 {
            return Err(EngineError::InvalidInput(
                "sample rate must be positive".into(),
            ));
        }
        if channels == 0 {
            return Err(EngineError::InvalidInput(
                "channels must be positive".into(),
            ));
        }
        if !crate::is_multiple_of(samples.len(), channels as usize) {
            return Err(EngineError::InvalidInput(format!(
                "sample count {} is not divisible by channels {}",
                samples.len(),
                channels
            )));
        }
        Ok(Self {
            sample_rate,
            channels,
            samples,
        })
    }

    /// サンプルレート（Hz）。
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// チャンネル数。
    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// フレーム数（チャンネルあたりのサンプル数）。
    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels as usize
    }

    /// インターリーブサンプル列全体。
    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    /// インターリーブサンプル列全体（可変参照）。
    pub fn samples_mut(&mut self) -> &mut [f32] {
        &mut self.samples
    }

    /// サンプル列を所有権ごと取り出す。
    pub fn into_samples(self) -> Vec<f32> {
        self.samples
    }

    /// フレーム・チャンネル指定で 1 サンプル取得する（範囲外は 0）。
    pub fn sample(&self, frame: usize, channel: usize) -> f32 {
        if frame >= self.frames() || channel >= self.channels as usize {
            return 0.0;
        }
        self.samples[frame * self.channels as usize + channel]
    }

    /// 全サンプルを無音にする。
    pub fn clear(&mut self) {
        self.samples.fill(0.0);
    }

    /// 絶対値の最大値（ピーク）。
    pub fn peak(&self) -> f32 {
        self.samples
            .iter()
            .fold(0.0_f32, |acc, &s| acc.max(s.abs()))
    }

    /// 全チャンネル・全フレームをまとめた RMS。
    pub fn rms(&self) -> f64 {
        if self.samples.is_empty() {
            return 0.0;
        }
        let sum: f64 = self.samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
        (sum / self.samples.len() as f64).sqrt()
    }

    /// 完全な無音か（浮動小数の微小ノイズは無音とみなさない）。
    pub fn is_silent(&self) -> bool {
        self.samples.iter().all(|&s| s == 0.0)
    }

    /// 指定フレーム範囲が完全に無音か。範囲は `0..frames` にクランプされる。
    pub fn frame_range_is_silent(&self, range: std::ops::Range<usize>) -> bool {
        let frames = self.frames();
        let start = range.start.min(frames);
        let end = range.end.min(frames);
        if start >= end {
            return true;
        }
        let ch = self.channels as usize;
        self.samples[start * ch..end * ch].iter().all(|&s| s == 0.0)
    }
}
