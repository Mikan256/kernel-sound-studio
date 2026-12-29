//! 音MAD 用の決定論的 DSP と音声デコードヘルパー（標準ライブラリのみ）。
//!
//! - 固定 OLA（フレーム長 1024、合成ホップ 256、シフト付き Hann 窓）による
//!   タイムストレッチと、線形補間 varispeed によるピッチシフト
//! - スライス抽出・フェード・正規化・ゲイン
//! - 振幅閾値による無音区間検出（自動スライス）
//! - 線形補間リサンプラ
//! - WAV は内蔵デコーダ、それ以外は任意の外部 `ffmpeg` をパイプ実行して WAV 化
//!
//! 乱数・現在時刻・並列加算に依存しない。同じ入力とパラメータから常に同じ
//! サンプル列を返す。

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::audio::AudioBuffer;
use crate::error::{EngineError, Result};
use crate::wav::decode_wav;

/// OLA の分析／合成フレーム長。
pub const OLA_FRAME: usize = 1024;
/// OLA の合成ホップ（75% オーバーラップ）。
pub const OLA_HOP: usize = 256;

fn invalid(message: impl Into<String>) -> EngineError {
    EngineError::InvalidInput(message.into())
}

/// `[start, end)` フレームをネイティブサンプルレートのまま取り出す。
///
/// `reverse == true` の場合はフレーム順を反転する。範囲は `0 <= start < end <= frames`。
pub fn extract_slice<S, E>(
    src: &AudioBuffer,
    start: S,
    end: E,
    reverse: bool,
) -> Result<AudioBuffer>
where
    S: TryInto<u64>,
    E: TryInto<u64>,
{
    let start = start
        .try_into()
        .map_err(|_| invalid("slice start is out of range"))?;
    let end = end
        .try_into()
        .map_err(|_| invalid("slice end is out of range"))?;
    let frames = src.frames() as u64;
    if start >= end {
        return Err(invalid(format!(
            "slice range [{start}, {end}) must be non-empty"
        )));
    }
    if end > frames {
        return Err(invalid(format!(
            "slice range [{start}, {end}) exceeds source frames {frames}"
        )));
    }
    let start = usize::try_from(start).map_err(|_| invalid("slice start overflows usize"))?;
    let end = usize::try_from(end).map_err(|_| invalid("slice end overflows usize"))?;
    let channels = src.channels() as usize;
    let mut samples = Vec::with_capacity((end - start) * channels);
    for frame in start..end {
        let base = frame * channels;
        samples.extend_from_slice(&src.samples()[base..base + channels]);
    }
    if reverse {
        let mut reversed = Vec::with_capacity(samples.len());
        for chunk in samples.chunks_exact(channels).rev() {
            reversed.extend_from_slice(chunk);
        }
        samples = reversed;
    }
    AudioBuffer::from_samples(src.sample_rate(), src.channels(), samples)
}

fn hann_window() -> Vec<f64> {
    (0..OLA_FRAME)
        .map(|n| {
            let phase = std::f64::consts::TAU * (n as f64 + 0.5) / OLA_FRAME as f64;
            0.5 - 0.5 * phase.cos()
        })
        .collect()
}

fn source_sample(input: &AudioBuffer, frame: i64, channel: usize) -> f64 {
    if frame < 0 || frame as usize >= input.frames() {
        return 0.0;
    }
    let channels = input.channels() as usize;
    if channel >= channels {
        return 0.0;
    }
    input.samples()[frame as usize * channels + channel] as f64
}

fn resample_with_step(
    input: &AudioBuffer,
    sample_rate: u32,
    step: f64,
    out_frames: usize,
) -> Result<AudioBuffer> {
    if !step.is_finite() || step <= 0.0 {
        return Err(invalid(format!(
            "resample step must be finite and positive, got {step}"
        )));
    }
    let channels = input.channels() as usize;
    let in_frames = input.frames();
    if out_frames == 0 || in_frames == 0 {
        return AudioBuffer::new(sample_rate, input.channels(), 0);
    }
    let mut samples = vec![0.0_f32; out_frames * channels];
    for n in 0..out_frames {
        let t = n as f64 * step;
        let floor = t.floor();
        let frac = t - floor;
        let i0 = floor as i64;
        let i1 = i0 + 1;
        for ch in 0..channels {
            let x0 = source_sample(input, i0, ch);
            let x1 = source_sample(input, i1, ch);
            let value = (1.0 - frac) * x0 + frac * x1;
            samples[n * channels + ch] = value as f32;
        }
    }
    AudioBuffer::from_samples(sample_rate, input.channels(), samples)
}

/// 線形補間で `input` を目標サンプルレート `sr` へリサンプルする。
///
/// 出力フレーム数は `max(1, round(frames * sr / source_sr))`（空入力は空のまま）。
/// 範囲外はゼロで補間し、アンチエイリアスフィルタは持たない。
pub fn resample_linear<R>(input: &AudioBuffer, sr: R) -> Result<AudioBuffer>
where
    R: TryInto<u32>,
{
    let target = sr
        .try_into()
        .map_err(|_| invalid("target sample rate is out of range"))?;
    if target == 0 {
        return Err(invalid("target sample rate must be positive"));
    }
    let source = input.sample_rate();
    if target == source {
        return Ok(input.clone());
    }
    if input.frames() == 0 {
        return AudioBuffer::new(target, input.channels(), 0);
    }
    let step = source as f64 / target as f64;
    let out_frames = ((input.frames() as f64) * target as f64 / source as f64)
        .round()
        .max(1.0) as usize;
    resample_with_step(input, target, step, out_frames)
}

/// 線形補間 varispeed。`ratio > 1` で高く短く、`ratio < 1` で低く長くなる。
///
/// 出力フレーム数は `max(1, round(frames / ratio))`、サンプルレートとチャンネル数は保持する。
pub fn varispeed<R>(input: &AudioBuffer, ratio: R) -> Result<AudioBuffer>
where
    R: Into<f64>,
{
    let ratio = ratio.into();
    if !ratio.is_finite() || ratio <= 0.0 {
        return Err(invalid(format!(
            "varispeed ratio must be finite and positive, got {ratio}"
        )));
    }
    if ratio == 1.0 {
        return Ok(input.clone());
    }
    if input.frames() == 0 {
        return AudioBuffer::new(input.sample_rate(), input.channels(), 0);
    }
    let out_frames = ((input.frames() as f64) / ratio).round().max(1.0) as usize;
    resample_with_step(input, input.sample_rate(), ratio, out_frames)
}

fn ola_stretch_to(input: &AudioBuffer, out_frames: usize) -> Result<AudioBuffer> {
    let channels = input.channels() as usize;
    let in_frames = input.frames();
    if in_frames == 0 || out_frames == 0 {
        return AudioBuffer::new(input.sample_rate(), input.channels(), 0);
    }
    if out_frames == in_frames {
        return Ok(input.clone());
    }
    let factor = out_frames as f64 / in_frames as f64;
    if !factor.is_finite() || !(0.0625..=16.0).contains(&factor) {
        return Err(invalid(format!(
            "time stretch factor must be in 0.0625..=16.0, got {factor}"
        )));
    }
    let window = hann_window();
    let src = input.samples();
    let mut acc = vec![0.0_f64; out_frames * channels];
    let mut wsum = vec![0.0_f64; out_frames];
    let mut synth_start = 0usize;
    while synth_start < out_frames {
        let analyze_start = (synth_start as f64 / factor).round() as i64;
        let max_n = OLA_FRAME.min(out_frames - synth_start);
        for (n, &weight) in window.iter().enumerate().take(max_n) {
            let a = analyze_start + n as i64;
            if a < 0 || a as usize >= in_frames {
                continue;
            }
            let s = synth_start + n;
            wsum[s] += weight;
            let a_idx = a as usize;
            for ch in 0..channels {
                acc[s * channels + ch] += weight * src[a_idx * channels + ch] as f64;
            }
        }
        synth_start += OLA_HOP;
    }
    let mut samples = vec![0.0_f32; out_frames * channels];
    for s in 0..out_frames {
        let total = wsum[s];
        if total > 0.0 {
            for ch in 0..channels {
                samples[s * channels + ch] = (acc[s * channels + ch] / total) as f32;
            }
        }
    }
    AudioBuffer::from_samples(input.sample_rate(), input.channels(), samples)
}

/// 固定 OLA（Hann 窓・75% オーバーラップ）でタイムストレッチする。
///
/// `factor = out_frames / input_frames` は最終的な長さ倍率で、`0.0625..=16.0` を
/// 受け付ける。出力長は `max(1, round(frames * factor))`。位相探索や相互相関は
/// 行わず、常に同じサンプル列を返す。
pub fn time_stretch<F>(input: &AudioBuffer, factor: F) -> Result<AudioBuffer>
where
    F: Into<f64>,
{
    let factor = factor.into();
    if !factor.is_finite() || factor <= 0.0 {
        return Err(invalid(format!(
            "time stretch factor must be finite and positive, got {factor}"
        )));
    }
    if !(0.0625..=16.0).contains(&factor) {
        return Err(invalid(format!(
            "time stretch factor must be in 0.0625..=16.0, got {factor}"
        )));
    }
    if input.frames() == 0 {
        return AudioBuffer::new(input.sample_rate(), input.channels(), 0);
    }
    if factor == 1.0 {
        return Ok(input.clone());
    }
    let out_frames = ((input.frames() as f64) * factor).round().max(1.0) as usize;
    ola_stretch_to(input, out_frames)
}

/// 半音単位のピッチシフト。出力フレーム数は入力と同一（長さ保持）。
///
/// 線形補間 varispeed で高さを変えた後、固定 OLA で元の長さへ戻す。
pub fn pitch_shift<S>(input: &AudioBuffer, semitones: S) -> Result<AudioBuffer>
where
    S: Into<f64>,
{
    let semitones = semitones.into();
    if !semitones.is_finite() {
        return Err(invalid(format!(
            "semitones must be finite, got {semitones}"
        )));
    }
    if semitones == 0.0 {
        return Ok(input.clone());
    }
    if input.frames() == 0 {
        return AudioBuffer::new(input.sample_rate(), input.channels(), 0);
    }
    let ratio = 2.0_f64.powf(semitones / 12.0);
    if !ratio.is_finite() || ratio <= 0.0 {
        return Err(invalid(format!(
            "pitch ratio is out of range for {semitones} semitones"
        )));
    }
    let shifted = varispeed(input, ratio)?;
    if shifted.frames() == input.frames() {
        return Ok(shifted);
    }
    ola_stretch_to(&shifted, input.frames())
}

/// フェード → 正規化 → ゲインの順で仕上げ処理を適用した新しいバッファを返す。
///
/// - フェードは出力先頭 `fade_in` フレームを線形 0→1、末尾 `fade_out` フレームを
///   線形 1→0 で減衰し、長さへクランプする。重なる場合は両ランプの積。
/// - `normalize == true` ならフェード後の全チャンネル絶対値最大を 1.0 に揃える
///   （無音は無変更）。
/// - 最後に `gain_db` を dB としてリニアゲインへ変換して乗算する。クリップしない。
pub fn apply_processing<G, F1, F2>(
    input: &AudioBuffer,
    gain_db: G,
    fade_in: F1,
    fade_out: F2,
    normalize: bool,
) -> Result<AudioBuffer>
where
    G: Into<f64>,
    F1: TryInto<u64>,
    F2: TryInto<u64>,
{
    let gain_db = gain_db.into();
    if !gain_db.is_finite() {
        return Err(invalid(format!("gain_db must be finite, got {gain_db}")));
    }
    let fade_in = fade_in
        .try_into()
        .map_err(|_| invalid("fade_in is out of range"))?;
    let fade_out = fade_out
        .try_into()
        .map_err(|_| invalid("fade_out is out of range"))?;

    let channels = input.channels() as usize;
    let frames = input.frames();
    let length = frames as u64;
    let fade_in = fade_in.min(length);
    let fade_out = fade_out.min(length);
    let gain = 10.0_f64.powf(gain_db / 20.0);

    let mut data: Vec<f64> = Vec::with_capacity(input.samples().len());
    for frame in 0..frames {
        let mut fade = 1.0_f64;
        if fade_in > 0 && (frame as u64) < fade_in {
            fade *= frame as f64 / fade_in as f64;
        }
        if fade_out > 0 && (frame as u64) >= length.saturating_sub(fade_out) {
            let remaining = length - 1 - (frame as u64).min(length - 1);
            fade *= remaining as f64 / fade_out as f64;
        }
        let base = frame * channels;
        for ch in 0..channels {
            data.push(input.samples()[base + ch] as f64 * fade);
        }
    }
    if normalize {
        let peak = data.iter().fold(0.0_f64, |acc, &s| acc.max(s.abs()));
        if peak > 0.0 {
            for sample in &mut data {
                *sample /= peak;
            }
        }
    }
    let samples = data.into_iter().map(|s| (s * gain) as f32).collect();
    AudioBuffer::from_samples(input.sample_rate(), input.channels(), samples)
}

fn threshold_linear(threshold_db: f64) -> f64 {
    if threshold_db.is_nan() {
        f64::INFINITY
    } else {
        10.0_f64.powf(threshold_db / 20.0)
    }
}

/// 振幅閾値から有音区間（フレーム範囲 `[start, end)`）を検出する。
///
/// 各フレームの全チャンネル RMS を `threshold_db`（dBFS）の線形値と比較し、
/// 有音フレームの連続区間を作る。`min_frames` 未満の無音ギャップは連結し、
/// 連結後に `min_frames` 未満となった区間は除外する。全フレーム無音なら空を返す。
pub fn detect_slices<T, M>(
    source: &AudioBuffer,
    threshold_db: T,
    min_frames: M,
) -> Vec<(usize, usize)>
where
    T: Into<f64>,
    M: TryInto<u64>,
{
    let frames = source.frames();
    if frames == 0 {
        return Vec::new();
    }
    let threshold = threshold_linear(threshold_db.into());
    let min_frames: usize = min_frames
        .try_into()
        .ok()
        .and_then(|value: u64| usize::try_from(value).ok())
        .unwrap_or(usize::MAX);
    let channels = source.channels() as usize;
    let samples = source.samples();
    let mut raw: Vec<(usize, usize)> = Vec::new();
    let mut active_start: Option<usize> = None;
    for frame in 0..frames {
        let base = frame * channels;
        let sum_sq: f64 = samples[base..base + channels]
            .iter()
            .map(|&s| {
                let v = s as f64;
                v * v
            })
            .sum();
        let rms = (sum_sq / channels as f64).sqrt();
        let active = rms > threshold;
        match (active, active_start) {
            (true, None) => active_start = Some(frame),
            (false, Some(start)) => {
                raw.push((start, frame));
                active_start = None;
            }
            _ => {}
        }
    }
    if let Some(start) = active_start {
        raw.push((start, frames));
    }

    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(raw.len());
    for range in raw {
        if let Some(last) = merged.last_mut()
            && range.0.saturating_sub(last.1) < min_frames
        {
            last.1 = range.1;
            continue;
        }
        merged.push(range);
    }
    merged.retain(|&(start, end)| end > start && end - start >= min_frames);
    merged
}

/// 音声ソースの形式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceFormat {
    /// RIFF/WAVE。
    Wav,
    /// MP3（ID3 タグまたは MPEG フレーム同期）。
    Mp3,
    /// FLAC。
    Flac,
    /// Ogg（Vorbis/Opus など）。
    Ogg,
    /// MP4/M4A（ISO BMFF の `ftyp`）。
    M4a,
}

impl SourceFormat {
    /// 表示用の形式名。
    pub fn name(self) -> &'static str {
        match self {
            SourceFormat::Wav => "WAV",
            SourceFormat::Mp3 => "MP3",
            SourceFormat::Flac => "FLAC",
            SourceFormat::Ogg => "OGG",
            SourceFormat::M4a => "M4A",
        }
    }
}

/// 先頭バイトのシグネチャから音声形式を判定する（拡張子だけに依存しない）。
pub fn sniff_source_format(bytes: &[u8], name: &str) -> Result<SourceFormat> {
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        return Ok(SourceFormat::Wav);
    }
    if bytes.starts_with(b"fLaC") {
        return Ok(SourceFormat::Flac);
    }
    if bytes.starts_with(b"OggS") {
        return Ok(SourceFormat::Ogg);
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        return Ok(SourceFormat::M4a);
    }
    if bytes.starts_with(b"ID3")
        || (bytes.len() >= 2 && bytes[0] == 0xff && (bytes[1] & 0xe0) == 0xe0)
    {
        return Ok(SourceFormat::Mp3);
    }
    Err(EngineError::UnsupportedFormat(format!(
        "{name}: unsupported or unrecognized audio signature"
    )))
}

fn resolve_ffmpeg_from(
    preferred: Option<OsString>,
    path: Option<OsString>,
) -> Result<Option<PathBuf>> {
    if let Some(value) = preferred {
        if value.is_empty() {
            return Err(EngineError::FfmpegUnavailable(
                "KSS_FFMPEG is set but empty".into(),
            ));
        }
        let candidate = PathBuf::from(&value);
        if !candidate.is_file() {
            return Err(EngineError::FfmpegUnavailable(format!(
                "KSS_FFMPEG does not point to a file: {}",
                candidate.display()
            )));
        }
        return Ok(Some(candidate));
    }
    let Some(path) = path else {
        return Ok(None);
    };
    let exe_name = format!("ffmpeg{}", std::env::consts::EXE_SUFFIX);
    for dir in std::env::split_paths(&path) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(&exe_name);
        if candidate.is_file() {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

fn resolve_ffmpeg_executable() -> Result<Option<PathBuf>> {
    resolve_ffmpeg_from(std::env::var_os("KSS_FFMPEG"), std::env::var_os("PATH"))
}

/// `KSS_FFMPEG` → `PATH` の順で ffmpeg 実行ファイルを解決する。
///
/// `KSS_FFMPEG` が設定されていて不正な場合は `None` にフォールバックせず
/// [`EngineError::FfmpegUnavailable`] を返す。
pub fn resolve_ffmpeg() -> Option<PathBuf> {
    resolve_ffmpeg_executable().ok().flatten()
}

fn decode_with_ffmpeg(bytes: &[u8], format: SourceFormat, hint: &str) -> Result<AudioBuffer> {
    let executable = resolve_ffmpeg_executable()?.ok_or_else(|| {
        EngineError::FfmpegUnavailable(format!(
            "{} decoding needs ffmpeg; install ffmpeg or set KSS_FFMPEG (WAV works without it)",
            format.name()
        ))
    })?;

    let mut child = Command::new(&executable)
        .args([
            "-v",
            "error",
            "-nostdin",
            "-i",
            "pipe:0",
            "-map",
            "0:a:0",
            "-vn",
            "-sn",
            "-dn",
            "-f",
            "wav",
            "-c:a",
            "pcm_f32le",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            EngineError::FfmpegFailed(format!("failed to start {}: {e}", executable.display()))
        })?;

    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| EngineError::FfmpegFailed("ffmpeg stdin is unavailable".into()))?;
    let input = bytes.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let output = child
        .wait_with_output()
        .map_err(|e| EngineError::FfmpegFailed(format!("failed while waiting for ffmpeg: {e}")))?;
    let _ = writer.join();

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let summary: String = stderr.trim().chars().take(512).collect();
        return Err(EngineError::FfmpegFailed(format!(
            "{hint}: ffmpeg でデコードできません: {summary}"
        )));
    }
    decode_wav(&output.stdout).map_err(|e| {
        EngineError::DecodeFailed(format!("{hint}: ffmpeg output is not a decodable WAV: {e}"))
    })
}

/// 音声バイト列をデコードする。WAV は内蔵デコーダ、圧縮形式は ffmpeg 経由。
pub fn decode_audio_bytes(bytes: &[u8]) -> Result<AudioBuffer> {
    decode_audio_bytes_with_hint(bytes, "audio")
}

/// 音声バイト列を表示用ヒント付きでデコードする。
///
/// WAV は ffmpeg を呼ばず内蔵デコーダで完結する。MP3/FLAC/OGG/M4A は
/// 外部 ffmpeg をパイプ実行し、その出力 WAV を内蔵デコーダで読む。
pub fn decode_audio_bytes_with_hint(bytes: &[u8], hint: &str) -> Result<AudioBuffer> {
    match sniff_source_format(bytes, hint)? {
        SourceFormat::Wav => decode_wav(bytes),
        other => decode_with_ffmpeg(bytes, other, hint),
    }
}

/// 音声ファイルをデコードする。WAV は内蔵デコーダ、圧縮形式は ffmpeg 経由。
pub fn decode_audio_path(path: &Path) -> Result<AudioBuffer> {
    let bytes = std::fs::read(path).map_err(|source| EngineError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let hint = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("audio");
    decode_audio_bytes_with_hint(&bytes, hint)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wav::encode_wav_pcm16;

    fn ramp(frames: usize, channels: u16, sample_rate: u32) -> AudioBuffer {
        let mut buf = AudioBuffer::new(sample_rate, channels, frames).unwrap();
        for frame in 0..frames {
            for ch in 0..channels as usize {
                buf.samples_mut()[frame * channels as usize + ch] =
                    (frame as f32 + ch as f32 * 0.01) / frames as f32;
            }
        }
        buf
    }

    fn tone_and_silence(parts: &[(f32, usize)], sample_rate: u32) -> AudioBuffer {
        let channels = 1u16;
        let total: usize = parts.iter().map(|&(_, frames)| frames).sum();
        let mut buf = AudioBuffer::new(sample_rate, channels, total).unwrap();
        let mut pos = 0usize;
        for &(amplitude, frames) in parts {
            for frame in 0..frames {
                let phase = std::f64::consts::TAU * 440.0 * pos as f64 / sample_rate as f64;
                buf.samples_mut()[pos] = (phase.sin() as f32) * amplitude;
                pos += 1;
                let _ = frame;
            }
        }
        buf
    }

    #[test]
    fn extract_slice_range_and_reverse() {
        let src = ramp(10, 2, 48_000);
        let forward = extract_slice(&src, 2u64, 5u64, false).unwrap();
        assert_eq!(forward.frames(), 3);
        assert_eq!(forward.channels(), 2);
        assert_eq!(forward.sample_rate(), 48_000);
        assert_eq!(forward.samples(), &src.samples()[4..10]);

        let reversed = extract_slice(&src, 2usize, 5usize, true).unwrap();
        let mut expected = Vec::new();
        for frame in (2..5).rev() {
            expected.extend_from_slice(&src.samples()[frame * 2..frame * 2 + 2]);
        }
        assert_eq!(reversed.samples(), expected.as_slice());

        assert!(extract_slice(&src, 5, 5, false).is_err());
        assert!(extract_slice(&src, 0, 11, false).is_err());
        assert!(extract_slice(&src, 6, 2, false).is_err());
    }

    #[test]
    fn resample_linear_identity_and_interpolation() {
        let src = AudioBuffer::from_samples(48_000, 1, vec![0.0, 1.0]).unwrap();
        let same = resample_linear(&src, 48_000u32).unwrap();
        assert_eq!(same, src);

        let up = resample_linear(&src, 96_000u32).unwrap();
        assert_eq!(up.sample_rate(), 96_000);
        assert_eq!(up.frames(), 4);
        let s = up.samples();
        assert!((s[0] - 0.0).abs() < 1e-6);
        assert!((s[1] - 0.5).abs() < 1e-6);
        assert!((s[2] - 1.0).abs() < 1e-6);
        assert!((s[3] - 0.5).abs() < 1e-6);

        let down = resample_linear(&src, 24_000u32).unwrap();
        assert_eq!(down.sample_rate(), 24_000);
        assert_eq!(down.frames(), 1);
        assert!(resample_linear(&src, 0u32).is_err());

        let stereo = ramp(8, 2, 44_100);
        let out = resample_linear(&stereo, 48_000u32).unwrap();
        assert_eq!(out.channels(), 2);
        assert_eq!(out.frames(), 9);
    }

    #[test]
    fn varispeed_changes_length_and_is_deterministic() {
        let src = ramp(8, 1, 48_000);
        let fast = varispeed(&src, 2.0).unwrap();
        assert_eq!(fast.frames(), 4);
        assert_eq!(fast.sample_rate(), 48_000);
        assert!((fast.samples()[1] - src.samples()[2]).abs() < 1e-6);

        let slow = varispeed(&src, 0.5).unwrap();
        assert_eq!(slow.frames(), 16);
        assert_eq!(slow, varispeed(&src, 0.5).unwrap());

        let identity = varispeed(&src, 1.0).unwrap();
        assert_eq!(identity, src);
        assert!(varispeed(&src, 0.0).is_err());
        assert!(varispeed(&src, f64::NAN).is_err());
    }

    #[test]
    fn time_stretch_hann_ola_length_and_determinism() {
        let mut constant = AudioBuffer::new(48_000, 2, 2048).unwrap();
        constant.samples_mut().fill(0.5);
        let stretched = time_stretch(&constant, 2.0).unwrap();
        assert_eq!(stretched.frames(), 4096);
        assert_eq!(stretched.channels(), 2);
        assert!(stretched.peak() > 0.4);
        assert!(
            stretched.samples()[..100]
                .iter()
                .all(|&s| (s - 0.5).abs() < 1e-4)
        );
        assert_eq!(stretched, time_stretch(&constant, 2.0).unwrap());

        let compressed = time_stretch(&constant, 0.5).unwrap();
        assert_eq!(compressed.frames(), 1024);
        let identity = time_stretch(&constant, 1.0).unwrap();
        assert_eq!(identity, constant);
        assert!(time_stretch(&constant, 0.01).is_err());
        assert!(time_stretch(&constant, 17.0).is_err());
        assert!(time_stretch(&constant, -1.0).is_err());
    }

    #[test]
    fn pitch_shift_preserves_length() {
        let src = tone_and_silence(&[(0.5, 4800)], 48_000);
        assert_eq!(pitch_shift(&src, 0i8).unwrap(), src);
        for semitones in [-12i8, -5, 7, 12, 24] {
            let shifted = pitch_shift(&src, semitones).unwrap();
            assert_eq!(shifted.frames(), src.frames(), "semitones={semitones}");
            assert_eq!(shifted.channels(), src.channels());
            assert_eq!(shifted.sample_rate(), src.sample_rate());
            assert!(shifted.peak() > 0.05, "semitones={semitones}");
            assert_eq!(shifted, pitch_shift(&src, semitones).unwrap());
        }
        assert!(pitch_shift(&src, f64::NAN).is_err());
        assert!(pitch_shift(&src, 100.0).is_err());
    }

    #[test]
    fn apply_processing_fade_normalize_then_gain() {
        let mut src = AudioBuffer::new(48_000, 1, 5).unwrap();
        src.samples_mut()
            .copy_from_slice(&[1.0, 1.0, 1.0, 1.0, 1.0]);

        let faded = apply_processing(&src, 0.0, 2u64, 2u64, false).unwrap();
        assert_eq!(faded.samples(), &[0.0, 0.5, 1.0, 0.5, 0.0]);

        let normalized = apply_processing(&src, 0.0, 0u64, 0u64, true).unwrap();
        // 入力ピークが 1.0 なので正規化のみでは変わらない。
        assert_eq!(normalized.samples(), &[1.0; 5]);

        let mut quiet = AudioBuffer::new(48_000, 2, 2).unwrap();
        for sample in quiet.samples_mut() {
            *sample = 0.25;
        }
        let norm = apply_processing(&quiet, 0.0_f32, 0u32, 0u32, true).unwrap();
        assert!((norm.peak() - 1.0).abs() < 1e-6);

        let silent = AudioBuffer::new(48_000, 1, 3).unwrap();
        let still_silent = apply_processing(&silent, 0.0, 0u64, 0u64, true).unwrap();
        assert!(still_silent.is_silent());

        // 正規化後にゲインが掛かる（-6.0206 dB ≒ 0.5）。
        let norm_then_gain =
            apply_processing(&quiet, -6.020_599_913_279_624_f64, 0u64, 0u64, true).unwrap();
        assert!((norm_then_gain.peak() - 0.5).abs() < 1e-5);

        // フェード長は長さへクランプされる。
        let clamped = apply_processing(&src, 0.0, 100u64, 100u64, false).unwrap();
        assert_eq!(clamped.frames(), 5);
        assert_eq!(clamped.samples()[0], 0.0);
        assert_eq!(clamped.samples()[4], 0.0);

        assert!(apply_processing(&src, f32::NAN, 0u64, 0u64, false).is_err());
    }

    fn levels(parts: &[(f32, usize)], sample_rate: u32) -> AudioBuffer {
        let total: usize = parts.iter().map(|&(_, frames)| frames).sum();
        let mut buf = AudioBuffer::new(sample_rate, 1, total).unwrap();
        let mut pos = 0usize;
        for &(amplitude, frames) in parts {
            buf.samples_mut()[pos..pos + frames].fill(amplitude);
            pos += frames;
        }
        buf
    }

    #[test]
    fn detect_slices_finds_silence_separated_regions() {
        let silence = AudioBuffer::new(48_000, 1, 1000).unwrap();
        assert!(detect_slices(&silence, -45.0, 100u64).is_empty());

        let full = levels(&[(0.5, 1000)], 48_000);
        assert_eq!(detect_slices(&full, -45.0, 100usize), vec![(0, 1000)]);

        // 1000 silent, 1000 tone, 1000 silent, 1500 tone, 500 silent
        let separated = levels(
            &[
                (0.0, 1000),
                (0.5, 1000),
                (0.0, 1000),
                (0.5, 1500),
                (0.0, 500),
            ],
            48_000,
        );
        assert_eq!(
            detect_slices(&separated, -45.0, 100u64),
            vec![(1000, 2000), (3000, 4500)]
        );

        // 短い無音ギャップは連結され、短い区間は除外される。
        let gapped = levels(
            &[
                (0.0, 200),
                (0.5, 500),
                (0.0, 50),
                (0.5, 500),
                (0.0, 200),
                (0.5, 50),
                (0.0, 200),
            ],
            48_000,
        );
        assert_eq!(detect_slices(&gapped, -45.0, 100u64), vec![(200, 1250)]);
    }

    #[test]
    fn decode_wav_bytes_and_path_without_ffmpeg() {
        let src = AudioBuffer::from_samples(48_000, 1, vec![0.25, -0.5, 0.0]).unwrap();
        let bytes = encode_wav_pcm16(&src);
        let decoded = decode_audio_bytes(&bytes).unwrap();
        assert_eq!(decoded.sample_rate(), 48_000);
        assert_eq!(decoded.channels(), 1);
        assert_eq!(decoded.frames(), 3);
        assert_eq!(
            sniff_source_format(&bytes, "test.wav").unwrap(),
            SourceFormat::Wav
        );

        let dir = std::env::temp_dir().join(format!("kss-mad-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("slice.wav");
        std::fs::write(&path, &bytes).unwrap();
        let from_path = decode_audio_path(&path).unwrap();
        assert_eq!(from_path.frames(), 3);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);

        let err = decode_audio_bytes(b"definitely not audio").unwrap_err();
        assert!(matches!(err, EngineError::UnsupportedFormat(_)));
        assert_eq!(
            sniff_source_format(b"fLaC\0\0\0", "x.flac").unwrap(),
            SourceFormat::Flac
        );
        assert_eq!(
            sniff_source_format(b"OggS\0\0\0", "x.ogg").unwrap(),
            SourceFormat::Ogg
        );
        assert_eq!(
            sniff_source_format(b"\0\0\0\0ftypM4A ", "x.m4a").unwrap(),
            SourceFormat::M4a
        );
        assert_eq!(
            sniff_source_format(b"ID3\x04\0\0\0\0\0\0", "x.mp3").unwrap(),
            SourceFormat::Mp3
        );
        assert_eq!(
            sniff_source_format(&[0xff, 0xfb, 0x90, 0x64], "x.mp3").unwrap(),
            SourceFormat::Mp3
        );
    }

    #[test]
    fn ffmpeg_resolution_rejects_bad_env_without_path_fallback() {
        let missing = std::env::temp_dir().join("kss-definitely-missing-ffmpeg");
        let err = resolve_ffmpeg_from(
            Some(OsString::from(missing.as_os_str())),
            Some(OsString::from("/usr/bin:/bin")),
        )
        .unwrap_err();
        assert!(matches!(err, EngineError::FfmpegUnavailable(_)));
        assert!(err.to_string().contains("KSS_FFMPEG"));

        let err = resolve_ffmpeg_from(Some(OsString::new()), None).unwrap_err();
        assert!(matches!(err, EngineError::FfmpegUnavailable(_)));
    }

    #[test]
    fn optional_ffmpeg_decodes_compressed_audio() {
        let Some(ffmpeg) = resolve_ffmpeg() else {
            eprintln!("skipping optional ffmpeg decode test: ffmpeg is not available");
            return;
        };
        let src = AudioBuffer::from_samples(48_000, 1, vec![0.25, -0.25, 0.5, -0.5]).unwrap();
        let wav = encode_wav_pcm16(&src);
        let mut child = Command::new(&ffmpeg)
            .args([
                "-v", "error", "-i", "pipe:0", "-map", "0:a:0", "-vn", "-c:a", "flac", "-f",
                "flac", "pipe:1",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let input = wav.clone();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
        let output = child.wait_with_output().unwrap();
        let _ = writer.join();
        if !output.status.success() || output.stdout.is_empty() {
            eprintln!("skipping optional ffmpeg decode test: flac encoder unavailable");
            return;
        }
        assert_eq!(
            sniff_source_format(&output.stdout, "tone.flac").unwrap(),
            SourceFormat::Flac
        );
        let decoded = decode_audio_bytes(&output.stdout).unwrap();
        assert_eq!(decoded.sample_rate(), 48_000);
        assert_eq!(decoded.channels(), 1);
        assert_eq!(decoded.frames(), 4);
        for (a, b) in decoded.samples().iter().zip(src.samples()) {
            assert!((a - b).abs() < 1e-4, "{a} vs {b}");
        }
    }
}
