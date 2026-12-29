//! 音MAD の音声ヘルパー（サイレンス検出・低レベルリサンプラ/OLA・デコード）。
//!
//! 乱数・システム時刻・並列加算順序に依存しない。スライス描画とパターン合成は
//! [`crate::render`] が担当し、ここでは既存の公開ラッパーと検出・補助関数を提供する。

use kss_core::MediaStore;
use kss_engine::{AudioBuffer, decode_wav};

use crate::error::{MadError, Result};
use crate::model::MadSlice;
use crate::state::MadState;

/// OLA のフレーム長。
pub const OLA_FRAME: usize = 1024;
/// OLA の合成ホップ。
pub const OLA_HOP: usize = 256;
/// OLA 倍率の下限。
pub const OLA_FACTOR_MIN: f64 = 0.0625;
/// OLA 倍率の上限。
pub const OLA_FACTOR_MAX: f64 = 16.0;
/// パターンの最大ループ回数。
pub const MAD_MAX_LOOPS: u32 = 64;

/// ネイティブ SR のフレーム範囲 `[start, end)`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameRange {
    pub start: u64,
    pub end: u64,
}

/// サイレンス自動スライスの検出パラメータ。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SilenceDetectParams {
    pub window_ms: f64,
    pub hop_ms: f64,
    pub threshold_db: f64,
    pub min_silence_ms: f64,
    pub pad_ms: f64,
    pub min_slice_ms: f64,
}

impl Default for SilenceDetectParams {
    fn default() -> Self {
        SilenceDetectParams {
            window_ms: 20.0,
            hop_ms: 10.0,
            threshold_db: -45.0,
            min_silence_ms: 150.0,
            pad_ms: 20.0,
            min_slice_ms: 100.0,
        }
    }
}

impl SilenceDetectParams {
    /// 仕様の範囲を検証する。
    pub fn validate(&self) -> Result<()> {
        let finite = |name: &str, value: f64| -> Result<()> {
            if !value.is_finite() {
                return Err(MadError::InvalidInput(format!(
                    "{name} must be finite, got {value}"
                )));
            }
            Ok(())
        };
        finite("window_ms", self.window_ms)?;
        finite("hop_ms", self.hop_ms)?;
        finite("threshold_db", self.threshold_db)?;
        finite("min_silence_ms", self.min_silence_ms)?;
        finite("pad_ms", self.pad_ms)?;
        finite("min_slice_ms", self.min_slice_ms)?;
        if !(1.0..=200.0).contains(&self.window_ms) {
            return Err(MadError::InvalidInput(format!(
                "window_ms must be in 1..=200, got {}",
                self.window_ms
            )));
        }
        if !(1.0..=self.window_ms).contains(&self.hop_ms) {
            return Err(MadError::InvalidInput(format!(
                "hop_ms must be in 1..=window_ms, got {}",
                self.hop_ms
            )));
        }
        if !(-90.0..=-10.0).contains(&self.threshold_db) {
            return Err(MadError::InvalidInput(format!(
                "threshold_db must be in -90..=-10, got {}",
                self.threshold_db
            )));
        }
        if !(0.0..=10_000.0).contains(&self.min_silence_ms) {
            return Err(MadError::InvalidInput(format!(
                "min_silence_ms must be in 0..=10000, got {}",
                self.min_silence_ms
            )));
        }
        if !(0.0..=1_000.0).contains(&self.pad_ms) {
            return Err(MadError::InvalidInput(format!(
                "pad_ms must be in 0..=1000, got {}",
                self.pad_ms
            )));
        }
        if !(1.0..=10_000.0).contains(&self.min_slice_ms) {
            return Err(MadError::InvalidInput(format!(
                "min_slice_ms must be in 1..=10000, got {}",
                self.min_slice_ms
            )));
        }
        Ok(())
    }
}

/// WAV シグネチャを確認し、WAV 以外は ffmpeg 必須の明示エラーにする。
fn sniff_wav(bytes: &[u8]) -> Result<()> {
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        return Ok(());
    }
    // 代表的な圧縮形式のシグネチャを確認して理由を具体的にする。
    let compressed = bytes.starts_with(b"ID3")
        || (bytes.len() >= 2 && bytes[0] == 0xff && (bytes[1] & 0xe0) == 0xe0)
        || bytes.starts_with(b"fLaC")
        || bytes.starts_with(b"OggS")
        || (bytes.len() >= 12 && &bytes[4..8] == b"ftyp");
    if compressed {
        Err(MadError::InvalidInput(
            "MP3/FLAC/OGG/M4A は ffmpeg が必要です（WAV は内蔵で利用できます）".into(),
        ))
    } else {
        Err(MadError::InvalidInput(
            "未対応または破損した音声形式です（WAV / 任意の ffmpeg が必要）".into(),
        ))
    }
}

/// メディア名とバイト列から音声をデコードする（現時点では WAV を内蔵デコード）。
pub fn decode_media_bytes(_name: &str, bytes: &[u8]) -> Result<AudioBuffer> {
    sniff_wav(bytes)?;
    Ok(decode_wav(bytes)?)
}

/// 線形補間リサンプラ。範囲外はゼロ補間し、`step = 1.0` は恒等。
pub fn resample_linear(input: &AudioBuffer, step: f64, out_frames: usize) -> Result<AudioBuffer> {
    if !step.is_finite() || step <= 0.0 {
        return Err(MadError::InvalidInput(format!(
            "resample step must be finite and positive, got {step}"
        )));
    }
    let channels = input.channels() as usize;
    let len = input.frames() as i64;
    let mut out = AudioBuffer::new(input.sample_rate(), input.channels(), out_frames)?;
    let src = input.samples();
    let dst = out.samples_mut();
    for n in 0..out_frames {
        let t = n as f64 * step;
        let floor = t.floor();
        let i = floor as i64;
        let f = t - floor;
        for ch in 0..channels {
            let x0 = if i >= 0 && i < len {
                src[i as usize * channels + ch] as f64
            } else {
                0.0
            };
            let x1 = if i + 1 >= 0 && i + 1 < len {
                src[(i + 1) as usize * channels + ch] as f64
            } else {
                0.0
            };
            dst[n * channels + ch] = ((1.0 - f) * x0 + f * x1) as f32;
        }
    }
    Ok(out)
}

/// 固定 OLA タイムストレッチ（フレーム長 1024、ホップ 256、シフト付き Hann 窓）。
pub fn ola_stretch(input: &AudioBuffer, factor: f64, out_frames: usize) -> Result<AudioBuffer> {
    if !factor.is_finite() || !(OLA_FACTOR_MIN..=OLA_FACTOR_MAX).contains(&factor) {
        return Err(MadError::InvalidInput(format!(
            "OLA factor must be finite and in {OLA_FACTOR_MIN}..={OLA_FACTOR_MAX}, got {factor}"
        )));
    }
    let channels = input.channels() as usize;
    let len = input.frames() as i64;
    if len == 0 && out_frames > 0 {
        return Err(MadError::InvalidInput("OLA input must not be empty".into()));
    }
    let mut out = AudioBuffer::new(input.sample_rate(), input.channels(), out_frames)?;
    let mut wsum = vec![0.0_f64; out_frames];
    let src = input.samples();
    let dst = out.samples_mut();
    let window: Vec<f64> = (0..OLA_FRAME)
        .map(|n| {
            0.5 - 0.5 * (2.0 * std::f64::consts::PI * (n as f64 + 0.5) / OLA_FRAME as f64).cos()
        })
        .collect();
    let mut synth_start = 0usize;
    while synth_start < out_frames {
        let analyze_start = (synth_start as f64 / factor).round() as i64;
        for (n, &w) in window.iter().enumerate() {
            let s = synth_start + n;
            let a = analyze_start + n as i64;
            if s < out_frames && a >= 0 && a < len {
                let a_idx = a as usize;
                let s_idx = s;
                for ch in 0..channels {
                    dst[s_idx * channels + ch] += (w * src[a_idx * channels + ch] as f64) as f32;
                }
                wsum[s_idx] += w;
            }
        }
        synth_start += OLA_HOP;
    }
    for s in 0..out_frames {
        let w = wsum[s];
        if w > 0.0 {
            for ch in 0..channels {
                let value = dst[s * channels + ch] as f64 / w;
                dst[s * channels + ch] = value as f32;
            }
        } else {
            for ch in 0..channels {
                dst[s * channels + ch] = 0.0;
            }
        }
    }
    Ok(out)
}

/// スライス 1 件をプロジェクト SR のステレオバッファへレンダリングする。
pub fn render_slice_audio(
    source: &AudioBuffer,
    slice: &MadSlice,
    project_sample_rate: u32,
) -> Result<AudioBuffer> {
    crate::render::render_slice_source(source, slice, project_sample_rate)
}

/// パターンをオフライン合成する（`loops` は 1..=64）。
pub fn render_pattern_audio(
    state: &MadState,
    media: &MediaStore,
    project_sample_rate: u32,
    loops: u32,
) -> Result<AudioBuffer> {
    crate::render::render_pattern(state, media, loops, project_sample_rate)
}

/// デコード済みネイティブ PCM から無音区間を検出する（§6 の決定的アルゴリズム）。
pub fn detect_silent_ranges(source: &AudioBuffer, params: &SilenceDetectParams) -> Vec<FrameRange> {
    let frames = source.frames();
    if frames == 0 {
        return Vec::new();
    }
    let channels = source.channels() as usize;
    let sr = source.sample_rate() as f64;
    let samples = source.samples();
    let mono: Vec<f64> = (0..frames)
        .map(|frame| {
            let base = frame * channels;
            let sum: f64 = samples[base..base + channels]
                .iter()
                .map(|&v| v as f64)
                .sum();
            sum / channels as f64
        })
        .collect();
    let window_frames = ((params.window_ms * sr / 1000.0).round() as usize).max(1);
    let hop_frames = ((params.hop_ms * sr / 1000.0).round() as usize).max(1);
    let min_silence_frames = (params.min_silence_ms * sr / 1000.0).round() as usize;
    let pad_frames = (params.pad_ms * sr / 1000.0).round() as u64;
    let min_slice_frames = (params.min_slice_ms * sr / 1000.0).round() as usize;
    let threshold = 10.0_f64.powf(params.threshold_db / 20.0);

    // 有音窓の連続区間。
    let mut runs: Vec<(usize, usize, usize)> = Vec::new();
    let mut k = 0usize;
    loop {
        let start = k.saturating_mul(hop_frames);
        if start >= frames {
            break;
        }
        let end = (start + window_frames).min(frames);
        let sum_sq: f64 = mono[start..end].iter().map(|v| v * v).sum();
        let rms = (sum_sq / (end - start) as f64).sqrt();
        if rms > threshold {
            if let Some(last) = runs.last_mut()
                && last.2 + 1 == k
            {
                last.1 = end;
                last.2 = k;
            } else {
                runs.push((start, end, k));
            }
        }
        k += 1;
    }

    // 短い無音ギャップを連結。
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end, _k) in runs {
        if let Some(last) = merged.last_mut() {
            let gap = start.saturating_sub(last.1);
            if gap == 0 || gap < min_silence_frames {
                last.1 = last.1.max(end);
                continue;
            }
        }
        merged.push((start, end));
    }

    // パディング＋重なり／隣接の結合。
    let mut padded: Vec<(u64, u64)> = Vec::new();
    for (start, end) in merged {
        let s = (start as u64).saturating_sub(pad_frames);
        let e = (end as u64 + pad_frames).min(frames as u64);
        if let Some(last) = padded.last_mut()
            && s <= last.1
        {
            last.1 = last.1.max(e);
        } else {
            padded.push((s, e));
        }
    }

    padded
        .into_iter()
        .filter(|&(s, e)| (e - s) as usize >= min_slice_frames && e > s)
        .map(|(start, end)| FrameRange { start, end })
        .collect()
}
