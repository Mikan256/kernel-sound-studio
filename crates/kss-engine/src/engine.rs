//! ドキュメントとメディアストアからオフライン／バッファ再生を行う共通エンジン。

use std::collections::HashMap;
use std::rc::Rc;

use kss_core::{ClipKind, Document, MediaId, SamplePos};

use crate::audio::AudioBuffer;
use crate::error::{EngineError, Result};
use crate::midi::{MidiEvent, MidiSynth, midi_events_from_document};
use crate::render::fade_gain;
use crate::transport::Transport;
use crate::wav::decode_wav;

/// デコード済みの非破壊オーディオ・リージョン。
#[derive(Debug, Clone)]
struct DecodedRegion {
    start_sample: i64,
    length: u64,
    offset: u64,
    fade_in: u64,
    fade_out: u64,
    source: Rc<AudioBuffer>,
}

/// ドキュメントから構築した決定論的な再生シーン。
///
/// オーディオはリージョンの参照・オフセット・長さ・フェードだけを保持し、
/// 元のメディア（[`kss_core::MediaStore`]）は変更しない。MIDI はドキュメントの
/// ノートをテンポマップでサンプル位置へ変換したイベント列として持つ。
#[derive(Debug, Clone)]
pub struct Engine {
    sample_rate: u32,
    channels: u16,
    regions: Vec<DecodedRegion>,
    midi_events: Vec<MidiEvent>,
}

impl Engine {
    /// ドキュメントを再生可能なシーンへ変換する。
    pub fn from_document(doc: &Document) -> Result<Self> {
        let expected_sr = doc.tempo_map().sample_rate().get();
        let channels = 2u16;
        let any_solo = doc.tracks().any(|t| t.solo());
        let is_audible = |track_id: kss_core::TrackId| -> bool {
            doc.track(track_id)
                .is_some_and(|t| !t.muted() && (!any_solo || t.solo()))
        };
        let mut decoded_cache: HashMap<MediaId, Rc<AudioBuffer>> = HashMap::new();
        let mut regions = Vec::new();
        for region in doc.regions() {
            if !is_audible(region.track_id()) {
                continue;
            }
            let clip = doc.clip(region.clip_id()).ok_or_else(|| {
                EngineError::InvalidInput(format!(
                    "region {} references missing clip {}",
                    region.id().as_u64(),
                    region.clip_id().as_u64()
                ))
            })?;
            let media_id = match clip.kind() {
                ClipKind::Audio { media_id } => media_id,
                ClipKind::Midi => continue,
            };
            let source = if let Some(buf) = decoded_cache.get(&media_id) {
                Rc::clone(buf)
            } else {
                let bytes = doc.media_store().bytes(media_id).ok_or_else(|| {
                    EngineError::InvalidInput(format!("missing media bytes for {media_id}"))
                })?;
                let buf = decode_wav(bytes).map_err(|e| match e {
                    EngineError::InvalidWav(m) => {
                        EngineError::InvalidWav(format!("media {media_id}: {m}"))
                    }
                    other => other,
                })?;
                if buf.sample_rate() != expected_sr {
                    return Err(EngineError::InvalidInput(format!(
                        "media {media_id} sample rate {} does not match tempo map {}",
                        buf.sample_rate(),
                        expected_sr
                    )));
                }
                if buf.channels() != 1 && buf.channels() != 2 {
                    return Err(EngineError::InvalidInput(format!(
                        "media {media_id} has {} channels; only mono/stereo are supported",
                        buf.channels()
                    )));
                }
                let rc = Rc::new(buf);
                decoded_cache.insert(media_id, Rc::clone(&rc));
                rc
            };
            regions.push(DecodedRegion {
                start_sample: region.start_sample().get(),
                length: region.length_samples(),
                offset: region.offset_samples().get() as u64,
                fade_in: region.fade_in_samples(),
                fade_out: region.fade_out_samples(),
                source,
            });
        }
        regions.sort_by_key(|r| r.start_sample);
        Ok(Self {
            sample_rate: expected_sr,
            channels,
            regions,
            midi_events: midi_events_from_document(doc),
        })
    }

    /// 出力サンプルレート。
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// 出力チャンネル数（常に 2）。
    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// 音楽的位置に対応する MIDI イベント列。
    pub fn midi_events(&self) -> &[MidiEvent] {
        &self.midi_events
    }

    /// デコード済みオーディオリージョン数。
    pub fn audio_region_count(&self) -> usize {
        self.regions.len()
    }

    /// `start` から `frames` フレーム分を既存のインターリーブ出力バッファへ書き込む。
    ///
    /// `out` の長さは `frames * channels` と一致すること。MIDI シンセの状態は
    /// 呼び出し側が保持し、ブロック分割しても結果が一致する。
    pub fn render_into(
        &self,
        start: SamplePos,
        out: &mut [f32],
        synth: &mut MidiSynth,
    ) -> Result<()> {
        let channels = self.channels as usize;
        if !crate::is_multiple_of(out.len(), channels) {
            return Err(EngineError::InvalidInput(format!(
                "output length {} is not divisible by channels {channels}",
                out.len()
            )));
        }
        let frames = out.len() / channels;
        out.fill(0.0);
        if frames == 0 {
            return Ok(());
        }
        let start_i = start.get();
        let Some(end_i) = start_i.checked_add(frames as i64) else {
            return Err(EngineError::InvalidInput(
                "render range overflows sample position".into(),
            ));
        };

        // オーディオ・リージョンの混合。
        for region in &self.regions {
            let r_start = region.start_sample;
            let r_end = r_start.saturating_add(region.length.min(i64::MAX as u64) as i64);
            let overlap_start = start_i.max(r_start);
            let overlap_end = end_i.min(r_end);
            if overlap_start >= overlap_end {
                continue;
            }
            let src_frames = region.source.frames() as u64;
            let src_channels = region.source.channels() as usize;
            for global in overlap_start..overlap_end {
                let local = global.saturating_sub(r_start).max(0) as u64;
                let src_frame = region.offset.saturating_add(local);
                if src_frame >= src_frames {
                    continue;
                }
                let gain = fade_gain(local, region.length, region.fade_in, region.fade_out);
                let out_frame = (global - start_i) as usize * channels;
                let src_base = src_frame as usize * src_channels;
                for ch in 0..channels {
                    let src_ch = if src_channels == 1 { 0 } else { ch };
                    out[out_frame + ch] +=
                        (region.source.samples()[src_base + src_ch] as f64 * gain) as f32;
                }
            }
        }

        // MIDI イベントはサンプル単位で適用し、簡易シンセで加算する。
        let events = &self.midi_events;
        let mut cursor = events.partition_point(|e| e.sample.get() < start_i);
        let has_events_in_range = cursor < events.len() && events[cursor].sample.get() < end_i;
        if has_events_in_range || synth.is_active() {
            for frame in 0..frames {
                let sample = start_i + frame as i64;
                while cursor < events.len() && events[cursor].sample.get() <= sample {
                    synth.apply(events[cursor].kind);
                    cursor += 1;
                }
                if synth.is_active() {
                    let s = synth.next_sample();
                    let base = frame * channels;
                    for ch in 0..channels {
                        out[base + ch] += s;
                    }
                }
            }
        }
        Ok(())
    }

    /// 指定区間を新しい [`AudioBuffer`] へオフラインレンダする（MIDI シンセは初期状態から）。
    pub fn render_range(&self, start: SamplePos, frames: u64) -> Result<AudioBuffer> {
        let frames_usize = usize::try_from(frames)
            .map_err(|_| EngineError::InvalidInput("frame count overflows usize".into()))?;
        let mut out = vec![0.0_f32; frames_usize * self.channels as usize];
        let mut synth = MidiSynth::new(self.sample_rate)?;
        self.render_into(start, &mut out, &mut synth)?;
        AudioBuffer::from_samples(self.sample_rate, self.channels, out)
    }

    /// 曲頭から `length` フレーム分をオフラインレンダする。
    pub fn render_offline(&self, length: u64) -> Result<AudioBuffer> {
        self.render_range(SamplePos::ZERO, length)
    }
}

/// トランスポートでエンジンを駆動するバッファ再生経路。
#[derive(Debug, Clone)]
pub struct Playback {
    engine: Engine,
    transport: Transport,
    synth: MidiSynth,
}

impl Playback {
    /// エンジンから再生状態を作る（停止状態・位置 0）。
    pub fn new(engine: Engine) -> Result<Self> {
        let synth = MidiSynth::new(engine.sample_rate)?;
        Ok(Self {
            engine,
            transport: Transport::new(),
            synth,
        })
    }

    /// 内部エンジンへの参照。
    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// トランスポートへの参照。
    pub fn transport(&self) -> &Transport {
        &self.transport
    }

    /// 現在の再生位置。
    pub fn position(&self) -> SamplePos {
        self.transport.position()
    }

    /// 再生を開始する。
    pub fn play(&mut self) {
        self.transport.play();
    }

    /// 再生を停止する。
    pub fn stop(&mut self) {
        self.transport.stop();
    }

    /// 位置を移動し、MIDI シンセの発音状態をリセットする。
    pub fn seek(&mut self, position: SamplePos) {
        self.transport.seek(position);
        self.synth.reset();
    }

    /// ループ範囲を設定する。
    pub fn set_loop(&mut self, range: Option<(SamplePos, SamplePos)>) -> Result<()> {
        self.transport.set_loop(range)
    }

    /// 呼び出し側の出力バッファへ `frames` フレームを書き込む。
    ///
    /// 停止中は無音を書き込み、位置を進めない。ループを跨ぐブロックも
    /// サンプル単位で分割してトランスポートを進めるため、ブロックサイズに
    /// 依存せず同じ音声になる。
    pub fn process_block(&mut self, out: &mut [f32], frames: usize) -> Result<()> {
        let channels = self.engine.channels as usize;
        let needed = frames
            .checked_mul(channels)
            .ok_or_else(|| EngineError::InvalidInput("block size overflow".into()))?;
        if out.len() < needed {
            return Err(EngineError::InvalidInput(format!(
                "output buffer too small: need {needed}, got {}",
                out.len()
            )));
        }
        let target = &mut out[..needed];
        target.fill(0.0);
        if !self.transport.is_playing() || frames == 0 {
            return Ok(());
        }
        let mut written = 0usize;
        let mut remaining = frames;
        while remaining > 0 {
            let Some((start, span)) = self.transport.next_span(remaining as u64) else {
                break;
            };
            let span = span as usize;
            let slice_start = written * channels;
            let slice_end = slice_start + span * channels;
            self.engine
                .render_into(start, &mut target[slice_start..slice_end], &mut self.synth)?;
            self.transport.consume(span as u64);
            written += span;
            remaining -= span;
        }
        Ok(())
    }
}
