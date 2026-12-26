//! スコア → 共通エンジン（kss-engine）再生イベントへのブリッジ。
//!
//! 譜面の再生変換（`kss_score_model::playback`）は kss-core のテンポマップで
//! サンプル位置へ解決済みであり、本ブリッジはそれをエンジンの
//! [`kss_engine::MidiEvent`] 列へそのまま写像する。同サンプルの順序
//! （NoteOff 先行）も再生変換側で保証済みである。

use kss_score_model::{PlaybackEventKind, Score};

/// スコアをエンジン再生用の MIDI イベント列へ変換する。
pub fn engine_midi_events(score: &Score) -> Vec<kss_engine::MidiEvent> {
    score
        .playback_events()
        .into_iter()
        .map(|e| kss_engine::MidiEvent {
            sample: e.sample,
            kind: match e.kind {
                PlaybackEventKind::NoteOn { pitch, velocity } => {
                    kss_engine::MidiEventKind::NoteOn {
                        note: pitch,
                        velocity,
                    }
                }
                PlaybackEventKind::NoteOff { pitch } => {
                    kss_engine::MidiEventKind::NoteOff { note: pitch }
                }
            },
        })
        .collect()
}
