//! ビット低減 FX（ビット深度量子化＋サンプルレート低減／サンプル＆ホールド）。
//!
//! 決定論的で、ブロック分割に依存しない状態機械として実装する。
//!
//! - サンプルレート低減: 入力フレームごとに `acc += target_sr` を進め、
//!   `acc >= source_sr` で新しいサンプルを取り込んで `acc -= source_sr`。
//!   先頭フレームは常に取り込む。これにより保持長は `floor/ceil(source/target)`
//!   の決定的なパターンになる。
//! - ビット深度: `levels = 2^(bit_depth - 1)` に対し
//!   `round(sample * levels)` を `[-levels, levels - 1]` にクランプし、
//!   `q / levels` へ戻す（mid-tread、引数は丸めで対称）。
//!   これは PCM 符号付き整数の正規化と整合する（例: 16 bit → /32768）。

use kss_engine::AudioBuffer;

/// ビット低減パラメータ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BitReductionParams {
    /// 量子化ビット深度（1..=32）。
    pub bit_depth: u8,
    /// 目標サンプルレート（Hz、1..=source_sample_rate）。
    pub target_sample_rate: u32,
}

impl BitReductionParams {
    /// パラメータを検証する。
    pub fn validate(&self, source_sample_rate: u32) -> Result<(), String> {
        if self.bit_depth == 0 || self.bit_depth > 32 {
            return Err(format!(
                "bit_depth must be in 1..=32, got {}",
                self.bit_depth
            ));
        }
        if source_sample_rate == 0 {
            return Err("source sample rate must be positive".into());
        }
        if self.target_sample_rate == 0 || self.target_sample_rate > source_sample_rate {
            return Err(format!(
                "target_sample_rate must be in 1..={source_sample_rate}, got {}",
                self.target_sample_rate
            ));
        }
        Ok(())
    }
}

/// 1 サンプルを指定ビット深度へ量子化する。
pub fn quantize_sample(sample: f32, bit_depth: u8) -> Result<f32, String> {
    if bit_depth == 0 || bit_depth > 32 {
        return Err(format!("bit_depth must be in 1..=32, got {bit_depth}"));
    }
    let levels = (1u64 << (bit_depth - 1)) as f64;
    let scaled = (sample as f64) * levels;
    let q = scaled.round().clamp(-levels, levels - 1.0);
    Ok((q / levels) as f32)
}

/// ステートフルなビット低減プロセッサ。
#[derive(Debug, Clone)]
pub struct BitReducer {
    params: BitReductionParams,
    source_sample_rate: u32,
    channels: u16,
    acc: u64,
    initialized: bool,
    held: Vec<f32>,
}

impl BitReducer {
    /// パラメータと入力サンプルレートから作る。
    pub fn new(params: BitReductionParams, source_sample_rate: u32) -> Result<Self, String> {
        params.validate(source_sample_rate)?;
        Ok(Self {
            params,
            source_sample_rate,
            channels: 0,
            acc: 0,
            initialized: false,
            held: Vec::new(),
        })
    }

    /// 現在のパラメータ。
    pub fn params(&self) -> BitReductionParams {
        self.params
    }

    /// 入力サンプルレート。
    pub fn source_sample_rate(&self) -> u32 {
        self.source_sample_rate
    }

    /// 状態をリセットする（保持サンプルと位相を消す）。
    pub fn reset(&mut self) {
        self.acc = 0;
        self.initialized = false;
        self.held.clear();
    }

    /// インターリーブ音声をインプレース処理する。
    pub fn process_in_place(&mut self, samples: &mut [f32], channels: u16) -> Result<(), String> {
        if channels == 0 {
            return Err("channels must be positive".into());
        }
        let ch = channels as usize;
        if !samples.len().is_multiple_of(ch) {
            return Err(format!(
                "sample count {} is not divisible by channels {channels}",
                samples.len()
            ));
        }
        if self.channels != channels {
            self.channels = channels;
            self.held = vec![0.0; ch];
        }
        let source_sr = self.source_sample_rate as u64;
        let target_sr = self.params.target_sample_rate as u64;
        let frames = samples.len() / ch;
        for frame in 0..frames {
            let base = frame * ch;
            let capture = if !self.initialized {
                self.initialized = true;
                self.acc = 0;
                true
            } else {
                self.acc += target_sr;
                if self.acc >= source_sr {
                    self.acc -= source_sr;
                    true
                } else {
                    false
                }
            };
            if capture {
                for c in 0..ch {
                    self.held[c] = quantize_sample(samples[base + c], self.params.bit_depth)?;
                }
            }
            samples[base..base + ch].copy_from_slice(&self.held[..ch]);
        }
        Ok(())
    }

    /// ブロックを処理して新しいバッファを返す。
    pub fn process_block(&mut self, input: &[f32], channels: u16) -> Result<Vec<f32>, String> {
        let mut out = input.to_vec();
        self.process_in_place(&mut out, channels)?;
        Ok(out)
    }
}

/// バッファ全体へ一度だけビット低減を適用する（単発オフライン用）。
pub fn apply_bit_reduction(
    buffer: &AudioBuffer,
    params: &BitReductionParams,
) -> Result<AudioBuffer, String> {
    let mut reducer = BitReducer::new(*params, buffer.sample_rate())?;
    let mut samples = buffer.samples().to_vec();
    reducer.process_in_place(&mut samples, buffer.channels())?;
    AudioBuffer::from_samples(buffer.sample_rate(), buffer.channels(), samples)
        .map_err(|e| e.to_string())
}
