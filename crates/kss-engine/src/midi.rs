//! ドキュメントのノートをサンプル位置付き MIDI イベント列へ変換する。
//! また、バッファ再生経路の参照用に決定的な簡易シンセを持つ。

use std::collections::BTreeMap;
use std::f64::consts::TAU;

use kss_core::{Document, SamplePos, TickPos};

use crate::error::{EngineError, Result};

/// MIDI イベント種別。並び順は同サンプル時に NoteOff を先にする。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MidiEventKind {
    /// ノートオフ。
    NoteOff {
        /// MIDI ノート番号。
        note: u8,
    },
    /// ノートオン。
    NoteOn {
        /// MIDI ノート番号。
        note: u8,
        /// ベロシティ（1..=127）。
        velocity: u8,
    },
}

/// サンプル位置を正とする 1 件の MIDI イベント。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MidiEvent {
    /// イベント発火位置（サンプル）。
    pub sample: SamplePos,
    /// イベント種別。
    pub kind: MidiEventKind,
}

/// ドキュメント内の全ノートをテンポマップでサンプル位置へ変換し、
/// サンプル順・同位置では NoteOff 優先で整列したイベント列を返す。
pub fn midi_events_from_document(doc: &Document) -> Vec<MidiEvent> {
    let tempo = doc.tempo_map();
    let mut events = Vec::with_capacity(doc.note_count() * 2);
    for note in doc.notes() {
        let start = note.start_tick();
        let end_tick = TickPos(start.get().saturating_add(note.length_ticks() as i64));
        let on_sample = tempo.ticks_to_samples(start);
        let off_sample = tempo.ticks_to_samples(end_tick).max(on_sample);
        events.push(MidiEvent {
            sample: on_sample,
            kind: MidiEventKind::NoteOn {
                note: note.pitch(),
                velocity: note.velocity(),
            },
        });
        events.push(MidiEvent {
            sample: off_sample,
            kind: MidiEventKind::NoteOff { note: note.pitch() },
        });
    }
    events.sort_by_key(event_sort_key);
    events
}

fn event_sort_key(e: &MidiEvent) -> (i64, u8, u8, u8) {
    match e.kind {
        MidiEventKind::NoteOff { note } => (e.sample.get(), 0, note, 0),
        MidiEventKind::NoteOn { note, velocity } => (e.sample.get(), 1, note, velocity),
    }
}

#[derive(Debug, Clone)]
struct Voice {
    phase: f64,
    increment: f64,
    amplitude: f64,
}

/// バッファ再生経路で MIDI イベントを鳴らすための簡易な単音正弦シンセ。
/// 各ノートは位相 0 から開始し、ノートオフで即座に停止する（決定的な参照実装）。
#[derive(Debug, Clone)]
pub struct MidiSynth {
    sample_rate: u32,
    voices: BTreeMap<u8, Voice>,
}

impl MidiSynth {
    /// サンプルレートを指定して作成する。
    pub fn new(sample_rate: u32) -> Result<Self> {
        if sample_rate == 0 {
            return Err(EngineError::InvalidInput(
                "sample rate must be positive".into(),
            ));
        }
        Ok(Self {
            sample_rate,
            voices: BTreeMap::new(),
        })
    }

    /// 発音中のボイスをすべて消す。
    pub fn reset(&mut self) {
        self.voices.clear();
    }

    /// 発音中か。
    pub fn is_active(&self) -> bool {
        !self.voices.is_empty()
    }

    /// ノートオン。
    pub fn note_on(&mut self, note: u8, velocity: u8) {
        if note > 127 || velocity == 0 {
            return;
        }
        let freq = 440.0 * 2.0_f64.powf((note as f64 - 69.0) / 12.0);
        self.voices.insert(
            note,
            Voice {
                phase: 0.0,
                increment: TAU * freq / self.sample_rate as f64,
                amplitude: velocity as f64 / 127.0 * 0.2,
            },
        );
    }

    /// ノートオフ。
    pub fn note_off(&mut self, note: u8) {
        self.voices.remove(&note);
    }

    /// イベントを適用する。
    pub fn apply(&mut self, kind: MidiEventKind) {
        match kind {
            MidiEventKind::NoteOn { note, velocity } => self.note_on(note, velocity),
            MidiEventKind::NoteOff { note } => self.note_off(note),
        }
    }

    /// 次の 1 フレーム分のモノラル信号を生成する。
    pub fn next_sample(&mut self) -> f32 {
        let mut sum = 0.0_f64;
        for voice in self.voices.values_mut() {
            sum += voice.phase.sin() * voice.amplitude;
            voice.phase += voice.increment;
            if voice.phase >= TAU {
                voice.phase -= TAU;
            }
        }
        sum as f32
    }
}
