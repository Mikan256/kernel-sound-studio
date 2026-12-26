//! 波形ピーク（表示用、純関数）。

use kss_engine::{AudioBuffer, fade_gain};

/// 1 列分の波形ピーク（全チャンネルの min/max）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Peak {
    /// 最小値。
    pub min: f32,
    /// 最大値。
    pub max: f32,
}

impl Peak {
    /// 無音ピーク。
    pub const ZERO: Self = Self { min: 0.0, max: 0.0 };

    /// 絶対値の最大値。
    pub fn abs_max(self) -> f32 {
        self.min.abs().max(self.max.abs())
    }
}

/// バッファの区間 `[start_frame, start_frame + length_frames)` を
/// `columns` 列のピークへ折りたたむ。フェードゲインを適用済みのため、
/// 表示は実際の再生音と一致する（フェード部は低く表示される）。
pub fn compute_peaks(
    source: &AudioBuffer,
    start_frame: u64,
    length_frames: u64,
    fade_in_frames: u64,
    fade_out_frames: u64,
    columns: usize,
) -> Vec<Peak> {
    if columns == 0 || length_frames == 0 {
        return Vec::new();
    }
    let channels = source.channels() as usize;
    let source_frames = source.frames() as u64;
    let samples = source.samples();
    let mut peaks = Vec::with_capacity(columns);
    for col in 0..columns {
        let col_start = (col as u64 * length_frames) / columns as u64;
        let col_end = ((col + 1) as u64 * length_frames) / columns as u64;
        let mut peak = Peak::ZERO;
        let mut frame = col_start;
        while frame < col_end {
            let src_frame = start_frame.saturating_add(frame);
            if src_frame < source_frames {
                let gain = fade_gain(frame, length_frames, fade_in_frames, fade_out_frames) as f32;
                let base = src_frame as usize * channels;
                for ch in 0..channels {
                    let v = samples[base + ch] * gain;
                    if v < peak.min {
                        peak.min = v;
                    }
                    if v > peak.max {
                        peak.max = v;
                    }
                }
            }
            frame += 1;
        }
        peaks.push(peak);
    }
    peaks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaks_cover_range_and_apply_fade() {
        let mut buf = AudioBuffer::new(48_000, 1, 4).unwrap();
        buf.samples_mut().copy_from_slice(&[0.0, 0.5, -0.5, 1.0]);
        let peaks = compute_peaks(&buf, 0, 4, 0, 0, 4);
        assert_eq!(peaks.len(), 4);
        assert_eq!(peaks[1].max, 0.5);
        assert_eq!(peaks[2].min, -0.5);
        // 頭フェード全長なら先頭は 0 になる。
        let faded = compute_peaks(&buf, 0, 4, 4, 0, 4);
        assert_eq!(faded[0].abs_max(), 0.0);
        assert!(compute_peaks(&buf, 0, 4, 0, 0, 0).is_empty());
    }
}
