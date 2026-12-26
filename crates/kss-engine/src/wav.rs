//! 外部クレートに依存しない最小 WAV デコーダ／PCM16 エンコーダ。
//!
//! 読み込みは PCM 8/16/24/32-bit と IEEE float 32/64-bit、および
//! WAVE_FORMAT_EXTENSIBLE の PCM/float サブタイプに対応する。
//! 書き出しは決定論的な PCM16（リニア PCM、RIFF/WAVE）のみ。

use crate::audio::AudioBuffer;
use crate::error::{EngineError, Result};

const FORMAT_PCM: u16 = 1;
const FORMAT_FLOAT: u16 = 3;
const FORMAT_EXTENSIBLE: u16 = 0xfffe;

fn u16_le(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}
fn u32_le(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

/// WAV バイト列をデコードする。
pub fn decode_wav(bytes: &[u8]) -> Result<AudioBuffer> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(EngineError::InvalidWav("missing RIFF/WAVE header".into()));
    }
    let mut pos = 12usize;
    let mut fmt: Option<(u16, u16, u32, u16, usize)> = None; // format, channels, sr, block_align, bits
    let mut data: Vec<u8> = Vec::new();
    let mut saw_data = false;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32_le(bytes, pos + 4) as usize;
        pos += 8;
        let end = pos
            .checked_add(size)
            .filter(|&e| e <= bytes.len())
            .ok_or_else(|| EngineError::InvalidWav("chunk size exceeds file".into()))?;
        if id == b"fmt " {
            if size < 16 {
                return Err(EngineError::InvalidWav("fmt chunk too short".into()));
            }
            let chunk = &bytes[pos..end];
            let mut format = u16_le(chunk, 0);
            let channels = u16_le(chunk, 2);
            let sample_rate = u32_le(chunk, 4);
            let block_align = u16_le(chunk, 12);
            let bits = u16_le(chunk, 14);
            if format == FORMAT_EXTENSIBLE {
                if size < 40 {
                    return Err(EngineError::InvalidWav(
                        "extensible fmt chunk too short".into(),
                    ));
                }
                format = u16_le(chunk, 24);
            }
            if channels == 0 || sample_rate == 0 {
                return Err(EngineError::InvalidWav(
                    "channels and sample rate must be positive".into(),
                ));
            }
            fmt = Some((format, channels, sample_rate, block_align, bits as usize));
        } else if id == b"data" {
            data.extend_from_slice(&bytes[pos..end]);
            saw_data = true;
        }
        pos = end + (size & 1);
    }
    if !saw_data {
        return Err(EngineError::InvalidWav("no data chunk".into()));
    }
    let (format, channels, sample_rate, block_align, bits) =
        fmt.ok_or_else(|| EngineError::InvalidWav("no fmt chunk".into()))?;
    let bytes_per_sample = match (format, bits) {
        (FORMAT_PCM, 8 | 16 | 24 | 32) => bits / 8,
        (FORMAT_FLOAT, 32 | 64) => bits / 8,
        _ => {
            return Err(EngineError::InvalidWav(format!(
                "unsupported format {format} / {bits} bits"
            )));
        }
    };
    let frame_bytes = bytes_per_sample * channels as usize;
    if block_align as usize != 0 && block_align as usize != frame_bytes {
        return Err(EngineError::InvalidWav(format!(
            "block align {block_align} does not match frame size {frame_bytes}"
        )));
    }
    if !crate::is_multiple_of(data.len(), frame_bytes) {
        return Err(EngineError::InvalidWav(
            "data size is not a multiple of frame size".into(),
        ));
    }
    let frames = data.len() / frame_bytes;
    let mut samples = Vec::with_capacity(frames * channels as usize);
    for frame in data.chunks_exact(frame_bytes) {
        for smp in frame.chunks_exact(bytes_per_sample) {
            let v = match (format, bits) {
                (FORMAT_PCM, 8) => (smp[0] as f32 - 128.0) / 128.0,
                (FORMAT_PCM, 16) => i16::from_le_bytes([smp[0], smp[1]]) as f32 / 32768.0,
                (FORMAT_PCM, 24) => {
                    let raw = (smp[0] as i32) | ((smp[1] as i32) << 8) | ((smp[2] as i32) << 16);
                    let signed = (raw << 8) >> 8;
                    signed as f32 / 8_388_608.0
                }
                (FORMAT_PCM, 32) => {
                    i32::from_le_bytes([smp[0], smp[1], smp[2], smp[3]]) as f32 / 2_147_483_648.0
                }
                (FORMAT_FLOAT, 32) => f32::from_le_bytes([smp[0], smp[1], smp[2], smp[3]]),
                (FORMAT_FLOAT, 64) => f64::from_le_bytes([
                    smp[0], smp[1], smp[2], smp[3], smp[4], smp[5], smp[6], smp[7],
                ]) as f32,
                _ => unreachable!("validated format/bits above"),
            };
            samples.push(v);
        }
    }
    AudioBuffer::from_samples(sample_rate, channels, samples)
}

/// 1 サンプルを PCM16 に量子化する（[-1, 1] にクランプし、四捨五入）。
pub fn quantize_pcm16(sample: f32) -> i16 {
    let clamped = sample.clamp(-1.0, 1.0) as f64;
    (clamped * 32767.0).round() as i16
}

/// 音声バッファを決定論的な PCM16 WAV バイト列へエンコードする。
pub fn encode_wav_pcm16(buffer: &AudioBuffer) -> Vec<u8> {
    let channels = buffer.channels();
    let sample_rate = buffer.sample_rate();
    let frames = buffer.frames() as u32;
    let data_len = frames * channels as u32 * 2;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&FORMAT_PCM.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * channels as u32 * 2).to_le_bytes());
    out.extend_from_slice(&(channels * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for &s in buffer.samples() {
        out.extend_from_slice(&quantize_pcm16(s).to_le_bytes());
    }
    out
}

/// ファイルから WAV を読み込む。
pub fn read_wav_file(path: &std::path::Path) -> Result<AudioBuffer> {
    let bytes = std::fs::read(path).map_err(|source| EngineError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    decode_wav(&bytes)
}

/// バッファを WAV ファイルへ書き出す（既存ファイルを壊さない原子的書き込み）。
pub fn write_wav_file_pcm16(path: &std::path::Path, buffer: &AudioBuffer) -> Result<()> {
    kss_core::fileio::atomic_write(path, &encode_wav_pcm16(buffer)).map_err(|e| match e {
        kss_core::CoreError::WriteIo { path, source } => EngineError::Io { path, source },
        other => EngineError::Core(other),
    })
}
