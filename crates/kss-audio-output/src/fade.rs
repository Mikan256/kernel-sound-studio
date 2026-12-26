//! 再生開始／停止／シーク／音源差し替え／ループ境界のクリック・ポップ抑制。
//!
//! ゲインのランプはフレーム単位で進むため、ブロック分割に依存せず
//! 同一の音声が得られる。割当・ロックは行わない（固定状態のみ）。

/// 再生開始時（およびシーク・差し替え後）のフェードイン長（フレーム）。
pub const FADE_IN_FRAMES: u32 = 512;
/// 停止・シーク・差し替え前に旧音源へ適用するフェードアウト長（フレーム）。
pub const FADE_OUT_FRAMES: u32 = 512;
/// ループ境界の前後に適用するマイクロフェード長（フレーム）。
pub const LOOP_FADE_FRAMES: usize = 64;
/// cpal コールバック側でフラッシュ（不連続）検知後に適用するフェードイン長。
pub const CALLBACK_FADE_FRAMES: u32 = 128;

/// フレーム単位でゲインを線形ランプする状態。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fader {
    current: f32,
    start: f32,
    target: f32,
    total_frames: u32,
    elapsed_frames: u32,
}

impl Default for Fader {
    fn default() -> Self {
        Self::new()
    }
}

impl Fader {
    /// ゲイン 0（無音）から始める。
    pub fn new() -> Self {
        Self {
            current: 0.0,
            start: 0.0,
            target: 0.0,
            total_frames: 0,
            elapsed_frames: 0,
        }
    }

    /// 現在のゲイン。
    pub fn gain(&self) -> f32 {
        self.current
    }

    /// ランプの目標ゲイン。
    pub fn target(&self) -> f32 {
        self.target
    }

    /// ランプ進行中か。
    pub fn is_fading(&self) -> bool {
        self.elapsed_frames < self.total_frames
    }

    /// ゲインを即座に固定する。
    pub fn snap_to(&mut self, gain: f32) {
        let gain = gain.clamp(0.0, 1.0);
        self.current = gain;
        self.start = gain;
        self.target = gain;
        self.total_frames = 0;
        self.elapsed_frames = 0;
    }

    /// 目標ゲインへ `frames` フレームでランプする。
    pub fn fade_to(&mut self, target: f32, frames: u32) {
        let target = target.clamp(0.0, 1.0);
        if frames == 0 || (self.current - target).abs() < f32::EPSILON {
            self.snap_to(target);
            return;
        }
        self.start = self.current;
        self.target = target;
        self.total_frames = frames;
        self.elapsed_frames = 0;
    }

    /// 再生開始用フェードイン（現在ゲインから 1.0 へ）。
    pub fn fade_in(&mut self, frames: u32) {
        self.fade_to(1.0, frames);
    }

    /// 停止・シーク・差し替え用フェードアウト（現在ゲインから 0 へ）。
    pub fn fade_out(&mut self, frames: u32) {
        self.fade_to(0.0, frames);
    }

    /// バッファへゲインをフレーム単位で適用し、ランプを進める。
    ///
    /// `samples` の長さはチャンネル数で割り切れる前提（端数は無視）。
    pub fn process(&mut self, samples: &mut [f32], channels: usize) {
        if channels == 0 || samples.is_empty() {
            return;
        }
        if !self.is_fading() && self.current == 1.0 {
            return;
        }
        let frames = samples.len() / channels;
        for frame in 0..frames {
            if self.is_fading() {
                self.elapsed_frames += 1;
                if self.elapsed_frames >= self.total_frames {
                    self.current = self.target;
                } else {
                    let t = self.elapsed_frames as f32 / self.total_frames as f32;
                    self.current = self.start + (self.target - self.start) * t;
                }
            }
            if self.current == 0.0 {
                samples[frame * channels..(frame + 1) * channels].fill(0.0);
            } else if self.current != 1.0 {
                for s in &mut samples[frame * channels..(frame + 1) * channels] {
                    *s *= self.current;
                }
            }
        }
    }
}

/// ループ境界フレームの前後へ短いディップ（往復ランプ）を適用する。
///
/// 境界直前はゲインが 0 へ近づき、直後も 0 から戻るため、
/// 波形の不連続でもクリックにならない。適用したら `true`。
pub fn apply_loop_boundary_fade(
    samples: &mut [f32],
    channels: usize,
    boundary_frame: usize,
    fade_frames: usize,
) -> bool {
    if channels == 0 || fade_frames == 0 || samples.is_empty() {
        return false;
    }
    let frames = samples.len() / channels;
    if boundary_frame > frames {
        return false;
    }
    let fade = fade_frames.min(frames.max(1));
    let pre_start = boundary_frame.saturating_sub(fade);
    for frame in pre_start..boundary_frame {
        let gain = (boundary_frame - frame) as f32 / fade as f32;
        let gain = gain.min(1.0);
        if gain < 1.0 {
            for s in &mut samples[frame * channels..(frame + 1) * channels] {
                *s *= gain;
            }
        }
    }
    let post_end = (boundary_frame + fade).min(frames);
    for frame in boundary_frame..post_end {
        let gain = (frame - boundary_frame + 1) as f32 / fade as f32;
        let gain = gain.min(1.0);
        if gain < 1.0 {
            for s in &mut samples[frame * channels..(frame + 1) * channels] {
                *s *= gain;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fade_in_starts_near_zero_and_reaches_full() {
        let mut fader = Fader::new();
        fader.fade_in(FADE_IN_FRAMES);
        let mut buf = vec![1.0f32; 1024 * 2];
        fader.process(&mut buf, 2);
        assert!(
            buf[0].abs() < 0.01,
            "first frame should be near zero: {}",
            buf[0]
        );
        assert!((buf[buf.len() - 2] - 1.0).abs() < f32::EPSILON);
        assert!(!fader.is_fading());
        assert_eq!(fader.gain(), 1.0);
    }

    #[test]
    fn fade_out_reaches_zero() {
        let mut fader = Fader::new();
        fader.snap_to(1.0);
        fader.fade_out(FADE_OUT_FRAMES);
        let mut buf = vec![1.0f32; 1024 * 2];
        fader.process(&mut buf, 2);
        assert_eq!(buf[buf.len() - 1], 0.0);
        assert_eq!(fader.gain(), 0.0);
    }

    #[test]
    fn fader_is_block_split_independent() {
        let render = |blocks: &[usize]| -> Vec<f32> {
            let mut fader = Fader::new();
            fader.fade_in(FADE_IN_FRAMES);
            let mut out = vec![1.0f32; 2048 * 2];
            let mut offset = 0usize;
            for &b in blocks {
                let slice = &mut out[offset * 2..(offset + b) * 2];
                fader.process(slice, 2);
                offset += b;
            }
            out
        };
        let whole = render(&[2048]);
        let split = render(&[1, 7, 64, 511, 1024, 441]);
        assert_eq!(split.len(), whole.len());
        assert_eq!(whole, split);
    }

    #[test]
    fn loop_boundary_fade_attenuates_boundary() {
        let mut buf = vec![1.0f32; 256 * 2];
        assert!(apply_loop_boundary_fade(&mut buf, 2, 128, LOOP_FADE_FRAMES));
        // 境界直前・直後はほぼ 0、十分離れた場所は 1.0 のまま。
        assert!(buf[(128 - 1) * 2].abs() < 0.05);
        assert!(buf[128 * 2].abs() < 0.05);
        assert_eq!(buf[0], 1.0);
        assert_eq!(buf[(256 - 1) * 2], 1.0);
    }
}
