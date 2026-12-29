//! スライス／パターンの決定論的レンダリングと PCM16 WAV 書出。
//!
//! デコード・抽出・ピッチ／ストレッチ・フェード等は `kss_engine::mad_dsp` を
//! そのまま利用し、書出は `kss_engine::write_wav_file_pcm16` の原子的書込を使う。

use std::collections::HashMap;
use std::path::Path;

use kss_core::{MediaId, MediaStore};
use kss_engine::{AudioBuffer, mad_dsp, write_wav_file_pcm16};

use crate::error::{MadError, Result};
use crate::model::{
    MAD_BPM_MAX, MAD_BPM_MIN, MAD_GAIN_DB_MAX, MAD_GAIN_DB_MIN, MAD_PATTERN_STEPS, MAD_PITCH_MAX,
    MAD_PITCH_MIN, MAD_STRETCH_MAX, MAD_STRETCH_MIN, MadSlice, SliceId,
};
use crate::state::MadState;

use crate::audio::MAD_MAX_LOOPS;

/// デコード済みネイティブ PCM とスライス定義から 1 スライスをレンダリングする。
pub fn render_slice_source(
    source: &AudioBuffer,
    slice: &MadSlice,
    project_sample_rate: u32,
) -> Result<AudioBuffer> {
    if project_sample_rate == 0 {
        return Err(MadError::InvalidInput(
            "project sample rate must be positive".into(),
        ));
    }
    if !(MAD_PITCH_MIN..=MAD_PITCH_MAX).contains(&slice.pitch) {
        return Err(MadError::InvalidInput(format!(
            "slice pitch must be in {MAD_PITCH_MIN}..={MAD_PITCH_MAX}, got {}",
            slice.pitch
        )));
    }
    if !slice.stretch.is_finite() || !(MAD_STRETCH_MIN..=MAD_STRETCH_MAX).contains(&slice.stretch) {
        return Err(MadError::InvalidInput(format!(
            "slice stretch must be finite and in {MAD_STRETCH_MIN}..={MAD_STRETCH_MAX}, got {}",
            slice.stretch
        )));
    }
    if !slice.gain_db.is_finite() || !(MAD_GAIN_DB_MIN..=MAD_GAIN_DB_MAX).contains(&slice.gain_db) {
        return Err(MadError::InvalidInput(format!(
            "slice gain_db must be finite and in {MAD_GAIN_DB_MIN}..={MAD_GAIN_DB_MAX}, got {}",
            slice.gain_db
        )));
    }

    // 1. 抽出（ネイティブ SR のフレーム範囲）。
    let extracted = mad_dsp::extract_slice(source, slice.start, slice.end, false)?;
    // 2. ステレオ化＋プロジェクト SR 化。
    let stereo = stereoize(&extracted)?;
    let x = if stereo.sample_rate() == project_sample_rate {
        stereo
    } else {
        mad_dsp::resample_linear(&stereo, project_sample_rate)?
    };

    // 3. ピッチ／ストレッチ（varispeed → 固定 OLA）。
    let len = x.frames();
    let mut z = if slice.pitch == 0 && (slice.stretch - 1.0).abs() < f64::EPSILON {
        x
    } else {
        let ratio = 2.0_f64.powf(slice.pitch as f64 / 12.0);
        let y = mad_dsp::varispeed(&x, ratio)?;
        let target_frames = ((len as f64 * slice.stretch).round() as usize).max(1);
        let factor = target_frames as f64 / y.frames() as f64;
        mad_dsp::time_stretch(&y, factor)?
    };

    // 4. リバース。
    if slice.reverse {
        reverse_frames(&mut z);
    }

    // 5-7. フェード → 正規化 → ゲイン。
    let processed = mad_dsp::apply_processing(
        &z,
        slice.gain_db as f64,
        slice.fade_in,
        slice.fade_out,
        slice.normalize,
    )?;
    z = processed;
    Ok(z)
}

fn stereoize(source: &AudioBuffer) -> Result<AudioBuffer> {
    if source.channels() == 2 {
        return Ok(source.clone());
    }
    let frames = source.frames();
    let channels = source.channels() as usize;
    let src = source.samples();
    let mut out = AudioBuffer::new(source.sample_rate(), 2, frames)?;
    let dst = out.samples_mut();
    for frame in 0..frames {
        let base = frame * channels;
        let value = if channels == 1 {
            src[base]
        } else {
            let sum: f64 = src[base..base + channels].iter().map(|&v| v as f64).sum();
            (sum / channels as f64) as f32
        };
        dst[frame * 2] = value;
        dst[frame * 2 + 1] = value;
    }
    Ok(out)
}

fn reverse_frames(buffer: &mut AudioBuffer) {
    let frames = buffer.frames();
    let channels = buffer.channels() as usize;
    let samples = buffer.samples_mut();
    for frame in 0..frames / 2 {
        let other = frames - 1 - frame;
        for channel in 0..channels {
            samples.swap(frame * channels + channel, other * channels + channel);
        }
    }
}

fn decode_slice_source(store: &MediaStore, slice: &MadSlice) -> Result<AudioBuffer> {
    let record = store
        .get(slice.media_id)
        .ok_or(MadError::MediaNotFound(slice.media_id))?;
    let bytes = store
        .bytes(slice.media_id)
        .ok_or(MadError::MediaNotFound(slice.media_id))?;
    Ok(mad_dsp::decode_audio_bytes_with_hint(
        bytes,
        record.original_name(),
    )?)
}

/// 状態とメディアストアから 1 スライスをプロジェクト SR のステレオへレンダリングする。
pub fn render_slice(
    state: &MadState,
    store: &MediaStore,
    slice_id: &SliceId,
    project_sample_rate: u32,
) -> Result<AudioBuffer> {
    let slice = state
        .slice(slice_id)
        .ok_or_else(|| MadError::SliceNotFound(slice_id.to_string()))?;
    let source = decode_slice_source(store, slice)?;
    render_slice_source(&source, slice, project_sample_rate)
}

/// 16 ステップパターンを `repeats` ループ分オフライン合成する（1..=64）。
pub fn render_pattern(
    state: &MadState,
    store: &MediaStore,
    repeats: u32,
    project_sample_rate: u32,
) -> Result<AudioBuffer> {
    if project_sample_rate == 0 {
        return Err(MadError::InvalidInput(
            "project sample rate must be positive".into(),
        ));
    }
    if repeats == 0 || repeats > MAD_MAX_LOOPS {
        return Err(MadError::InvalidInput(format!(
            "repeats must be in 1..={MAD_MAX_LOOPS}, got {repeats}"
        )));
    }
    let bpm = state.pattern.bpm;
    if !bpm.is_finite() || !(MAD_BPM_MIN..=MAD_BPM_MAX).contains(&bpm) {
        return Err(MadError::InvalidInput(format!(
            "bpm must be finite and in {MAD_BPM_MIN}..={MAD_BPM_MAX}, got {bpm}"
        )));
    }
    let step_frames = ((project_sample_rate as f64 * 60.0 / bpm / 4.0).round() as usize).max(1);
    let loop_frames = step_frames
        .checked_mul(MAD_PATTERN_STEPS)
        .ok_or_else(|| MadError::InvalidInput("pattern loop length overflow".into()))?;
    let total_frames = loop_frames
        .checked_mul(repeats as usize)
        .ok_or_else(|| MadError::InvalidInput("pattern output length overflow".into()))?;
    let mut out = AudioBuffer::new(project_sample_rate, 2, total_frames)?;
    let mut decoded: HashMap<MediaId, AudioBuffer> = HashMap::new();

    for (step_index, step) in state.pattern.steps.iter().enumerate() {
        if !step.on {
            continue;
        }
        let slice_id = step.slice.as_ref().ok_or_else(|| {
            MadError::InvalidInput(format!("step {step_index} is on but has no slice"))
        })?;
        let slice = state
            .slice(slice_id)
            .ok_or_else(|| MadError::SliceNotFound(slice_id.to_string()))?;
        if let std::collections::hash_map::Entry::Vacant(entry) = decoded.entry(slice.media_id) {
            let source = decode_slice_source(store, slice)?;
            entry.insert(source);
        }
        let source = &decoded[&slice.media_id];
        let effective_pitch = (slice.pitch as i16 + step.pitch as i16)
            .clamp(MAD_PITCH_MIN as i16, MAD_PITCH_MAX as i16) as i8;
        let mut spec = slice.clone();
        spec.pitch = effective_pitch;
        let rendered = render_slice_source(source, &spec, project_sample_rate)?;
        let velocity = step.velocity as f32 / 127.0;
        let offset_in_loop = step_index * step_frames;
        for loop_index in 0..repeats as usize {
            let trigger = loop_index * loop_frames + offset_in_loop;
            let samples = out.samples_mut();
            for frame in 0..rendered.frames() {
                let dest = trigger + frame;
                if dest >= total_frames {
                    break;
                }
                samples[dest * 2] += rendered.sample(frame, 0) * velocity;
                samples[dest * 2 + 1] += rendered.sample(frame, 1) * velocity;
            }
        }
    }
    Ok(out)
}

/// パターンを PCM16 WAV として原子的に書き出す。
pub fn export_pattern_wav(
    state: &MadState,
    store: &MediaStore,
    path: &Path,
    repeats: u32,
    project_sample_rate: u32,
) -> Result<()> {
    let buffer = render_pattern(state, store, repeats, project_sample_rate)?;
    write_wav_file_pcm16(path, &buffer)?;
    Ok(())
}
