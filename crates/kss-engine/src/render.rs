//! 非破壊 WAV 編集（トリム・フェード・ゲイン）と決定論的リファレンス音源。

use crate::audio::AudioBuffer;
use crate::error::{EngineError, Result};

/// WAV に適用する非破壊編集パラメータ。
///
/// 原本バッファは変更せず、新しいバッファを返す。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProcessParams {
    /// 入力の先頭から読み飛ばすフレーム数（トリム開始）。
    pub offset_frames: u64,
    /// 出力するフレーム数。`None` なら入力の残り全体。
    pub length_frames: Option<u64>,
    /// 頭フェード長（フレーム）。出力長以下であること。
    pub fade_in_frames: u64,
    /// 末尾フェード長（フレーム）。出力長以下であること。
    pub fade_out_frames: u64,
    /// ゲイン（dB）。0 dB は無変更、-6.0206 dB は約 0.5 倍。
    pub gain_db: f64,
}

impl Default for ProcessParams {
    fn default() -> Self {
        Self {
            offset_frames: 0,
            length_frames: None,
            fade_in_frames: 0,
            fade_out_frames: 0,
            gain_db: 0.0,
        }
    }
}

/// 区間 `length` 内の位置 `index` に掛ける線形フェードゲイン。
///
/// 頭フェードは `index / fade_in`、末尾フェードは
/// `(length - 1 - index) / fade_out`。重なった場合は両方を掛ける。
/// フェード外は 1.0、フェード端は 0.0 になる。
pub fn fade_gain(index: u64, length: u64, fade_in: u64, fade_out: u64) -> f64 {
    let mut gain = 1.0_f64;
    if fade_in > 0 && index < fade_in {
        gain *= index as f64 / fade_in as f64;
    }
    if fade_out > 0 && length > 0 && index >= length.saturating_sub(fade_out) {
        let remaining = length - 1 - index.min(length - 1);
        gain *= remaining as f64 / fade_out as f64;
    }
    gain
}

/// dB をリニアゲインへ変換する（有限値のみ）。
pub fn db_to_linear(gain_db: f64) -> Result<f64> {
    if !gain_db.is_finite() {
        return Err(EngineError::InvalidInput(format!(
            "gain_db must be finite, got {gain_db}"
        )));
    }
    Ok(10.0_f64.powf(gain_db / 20.0))
}

/// 入力バッファにトリム・フェード・ゲインを適用した新しいバッファを返す。
/// 出力長を超える区間では、ソース範囲外は無音として扱う。
pub fn render_processed(source: &AudioBuffer, params: &ProcessParams) -> Result<AudioBuffer> {
    let source_frames = source.frames() as u64;
    let length = match params.length_frames {
        Some(n) => n,
        None => source_frames.saturating_sub(params.offset_frames),
    };
    if length == 0 {
        return Err(EngineError::InvalidInput(
            "render length must be greater than zero".into(),
        ));
    }
    if params.fade_in_frames > length {
        return Err(EngineError::InvalidInput(format!(
            "fade_in_frames {} exceeds length {}",
            params.fade_in_frames, length
        )));
    }
    if params.fade_out_frames > length {
        return Err(EngineError::InvalidInput(format!(
            "fade_out_frames {} exceeds length {}",
            params.fade_out_frames, length
        )));
    }
    let linear_gain = db_to_linear(params.gain_db)?;
    let channels = source.channels() as usize;
    let frames = usize::try_from(length)
        .map_err(|_| EngineError::InvalidInput("length overflows usize".into()))?;
    let mut out = AudioBuffer::new(source.sample_rate(), source.channels(), frames)?;
    let out_samples = out.samples_mut();
    let src = source.samples();
    for frame in 0..frames {
        let src_frame = params.offset_frames.saturating_add(frame as u64);
        let gain = linear_gain
            * fade_gain(
                frame as u64,
                length,
                params.fade_in_frames,
                params.fade_out_frames,
            );
        if src_frame < source_frames {
            let base = src_frame as usize * channels;
            for ch in 0..channels {
                out_samples[frame * channels + ch] = (src[base + ch] as f64 * gain) as f32;
            }
        }
    }
    Ok(out)
}

/// 決定的リファレンス音源（整数固定小数点の三角波、振幅 0.25）を作る。
///
/// 浮動小数の三角関数を使わないため、Linux/Windows 間でも同じ PCM16 バイト列に
/// なりやすい（ゴールデン WAV テスト用）。`frequency` は 0 より大きく、
/// サンプルレートの半分未満であること。
pub fn reference_tone(
    sample_rate: u32,
    channels: u16,
    frames: usize,
    frequency: f64,
) -> Result<AudioBuffer> {
    if !frequency.is_finite() || frequency <= 0.0 || frequency >= sample_rate as f64 / 2.0 {
        return Err(EngineError::InvalidInput(format!(
            "frequency must be in (0, sample_rate/2), got {frequency}"
        )));
    }
    let mut out = AudioBuffer::new(sample_rate, channels, frames)?;
    // 32.32 固定小数点の位相増分。1 周期 = 2^32。
    let step = ((frequency * 4_294_967_296.0) / sample_rate as f64).round() as u64;
    let mut phase = 0u64;
    let samples = out.samples_mut();
    const HALF: u64 = 1 << 31;
    const FULL: u64 = 1 << 32;
    for frame in 0..frames {
        let p = phase & (FULL - 1);
        // 三角波: 0 -> +1 -> 0 -> -1 -> 0（振幅は 0.25）
        let unit = if p < HALF {
            p as f32 / HALF as f32
        } else {
            2.0 - (p as f32) / HALF as f32
        };
        let value = unit * 0.25;
        for ch in 0..channels as usize {
            samples[frame * channels as usize + ch] = value;
        }
        phase = phase.wrapping_add(step);
    }
    Ok(out)
}
