//! プラグイン遅延補正（PDC: Plugin Delay Compensation）。
//!
//! 各プラグインチェーンは自身のレイテンシを報告する。並列パスの最大レイテンシに
//! 合わせて短いパスを遅延させることで、位相・タイミングを揃える。

use crate::error::{PluginError, Result};

/// 固定フレーム数のインターリーブ遅延ライン（ブロック分割非依存）。
#[derive(Debug, Clone, PartialEq)]
pub struct DelayLine {
    delay_frames: usize,
    channels: usize,
    buffer: Vec<f32>,
    pos: usize,
}

impl DelayLine {
    /// 指定フレーム遅延・チャンネル数で作る（初期状態は無音）。
    pub fn new(delay_frames: usize, channels: usize) -> Result<Self> {
        if channels == 0 {
            return Err(PluginError::InvalidInput(
                "delay line channels must be positive".into(),
            ));
        }
        let len = delay_frames
            .checked_mul(channels)
            .ok_or_else(|| PluginError::InvalidInput("delay line size overflow".into()))?;
        Ok(Self {
            delay_frames,
            channels,
            buffer: vec![0.0; len],
            pos: 0,
        })
    }

    /// 遅延フレーム数。
    pub fn delay_frames(&self) -> usize {
        self.delay_frames
    }

    /// 入力を遅延させた新しいバッファを返す。
    pub fn process(&mut self, input: &[f32]) -> Result<Vec<f32>> {
        if !input.len().is_multiple_of(self.channels) {
            return Err(PluginError::InvalidInput(format!(
                "input length {} is not divisible by channels {}",
                input.len(),
                self.channels
            )));
        }
        if self.delay_frames == 0 {
            return Ok(input.to_vec());
        }
        let frames = input.len() / self.channels;
        let mut out = vec![0.0_f32; input.len()];
        for frame in 0..frames {
            let base = frame * self.channels;
            for c in 0..self.channels {
                let idx = self.pos * self.channels + c;
                out[base + c] = self.buffer[idx];
                self.buffer[idx] = input[base + c];
            }
            self.pos += 1;
            if self.pos >= self.delay_frames {
                self.pos = 0;
            }
        }
        Ok(out)
    }
}

/// 複数パスのレイテンシを最大値へ揃える PDC プラン兼プロセッサ。
#[derive(Debug, Clone)]
pub struct PdcCompensator {
    path_latencies: Vec<u32>,
    target_latency: u32,
    lines: Vec<DelayLine>,
}

impl PdcCompensator {
    /// 各パスの報告レイテンシから補正器を作る。
    ///
    /// 目標レイテンシ = 最大報告値。各パスは `target - latency` フレーム遅延される。
    pub fn new(path_latencies: &[u32], channels: usize) -> Result<Self> {
        let target_latency = path_latencies.iter().copied().max().unwrap_or(0);
        let mut lines = Vec::with_capacity(path_latencies.len());
        for &lat in path_latencies {
            let comp = target_latency.saturating_sub(lat);
            lines.push(DelayLine::new(comp as usize, channels)?);
        }
        Ok(Self {
            path_latencies: path_latencies.to_vec(),
            target_latency,
            lines,
        })
    }

    /// パス数。
    pub fn path_count(&self) -> usize {
        self.path_latencies.len()
    }

    /// 揃えた後の目標レイテンシ（サンプル）。
    pub fn target_latency(&self) -> u32 {
        self.target_latency
    }

    /// 指定パスに追加される補正遅延（サンプル）。
    pub fn compensation_for(&self, path: usize) -> u32 {
        self.path_latencies
            .get(path)
            .map(|&lat| self.target_latency.saturating_sub(lat))
            .unwrap_or(0)
    }

    /// パス出力へ補正遅延を適用する。
    pub fn process_path(&mut self, path: usize, input: &[f32]) -> Result<Vec<f32>> {
        let count = self.lines.len();
        let line = self.lines.get_mut(path).ok_or_else(|| {
            PluginError::InvalidInput(format!("PDC path {path} out of range for {count} paths"))
        })?;
        line.process(input)
    }
}

/// プラグインレイテンシの合計（直列チェーン用、飽和加算）。
pub fn total_latency_samples(latencies: &[u32]) -> u32 {
    latencies.iter().fold(0u32, |acc, &v| acc.saturating_add(v))
}
