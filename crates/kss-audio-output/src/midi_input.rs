//! 外部 MIDI 入力（任意機能 `midi-input`、midir 使用）。
//!
//! デバイス不在・機能無効・接続失敗は起動を止めず、状態ラベルとして
//! 呼び出し側へ返して継続する。MIDI スレッドからの投入は
//! [`crate::live::LiveHandle`] のロックフリー制御キューへの
//! 投入のみであり、音声コールバック経路は変更しない。
//!
//! `midi-input` 機能が無いビルドでは、パーサと無効状態の報告だけが
//! 利用できる（実デバイス接続は行わない）。

use crate::live::{ControlEvent, LiveHandle};

/// 生 MIDI バイト列を試聴制御イベントへ変換する（仕様テスト可能な純関数）。
///
/// 対応: ノートオン（0x90、ベロシティ 0 はノートオフとして扱う）、
/// ノートオフ（0x80）、オールノートオフ CC123（0xB0）。それ以外は `None`。
pub fn midi_bytes_to_event(bytes: &[u8]) -> Option<ControlEvent> {
    let &status = bytes.first()?;
    let command = status & 0xF0;
    let data1 = *bytes.get(1)?;
    match command {
        0x90 => {
            let velocity = *bytes.get(2)?;
            if velocity == 0 {
                Some(ControlEvent::NoteOff {
                    note: data1,
                    offset_frames: 0,
                })
            } else {
                Some(ControlEvent::NoteOn {
                    note: data1,
                    velocity,
                    offset_frames: 0,
                })
            }
        }
        0x80 => Some(ControlEvent::NoteOff {
            note: data1,
            offset_frames: 0,
        }),
        0xB0 if data1 == 123 => Some(ControlEvent::AllNotesOff { offset_frames: 0 }),
        _ => None,
    }
}

/// MIDI 入力の接続状態（起動継続のための明示表現）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MidiInputStatus {
    /// デバイスへ接続中。
    Connected(String),
    /// 利用できる入力ポートが無い。
    NoDevice(String),
    /// 機能無効化・設定による無効（`KSS_MIDI_INPUT=off` 等）。
    Disabled(String),
    /// 接続を試みたが失敗した。
    Failed(String),
}

impl MidiInputStatus {
    /// 表示用ラベル。
    pub fn label(&self) -> String {
        match self {
            MidiInputStatus::Connected(name) => format!("midi:{name}"),
            MidiInputStatus::NoDevice(reason) => format!("midi unavailable ({reason})"),
            MidiInputStatus::Disabled(reason) => format!("midi disabled ({reason})"),
            MidiInputStatus::Failed(reason) => format!("midi failed ({reason})"),
        }
    }
}

/// 接続中の MIDI 入力セッション。ドロップすると接続を閉じる。
pub struct MidiInputSession {
    status: MidiInputStatus,
    #[cfg(feature = "midi-input")]
    #[allow(dead_code)]
    connection: Option<midir::MidiInputConnection<()>>,
}

impl std::fmt::Debug for MidiInputSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MidiInputSession")
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

impl MidiInputSession {
    /// セッションの状態。
    pub fn status(&self) -> &MidiInputStatus {
        &self.status
    }
}

/// 外部 MIDI 入力を試行接続する。失敗してもエラーにせず状態を返す。
///
/// - 機能 `midi-input` が無いビルド: 常に [`MidiInputStatus::Disabled`]。
/// - ポートが無い環境: [`MidiInputStatus::NoDevice`] で起動継続。
/// - 最初のポートへ接続できた場合のみ [`MidiInputStatus::Connected`]。
pub fn try_start_midi_input(handle: &LiveHandle) -> (MidiInputStatus, Option<MidiInputSession>) {
    #[cfg(feature = "midi-input")]
    {
        let input = match midir::MidiInput::new("kss-live-input") {
            Ok(input) => input,
            Err(e) => {
                let status = MidiInputStatus::Failed(format!("MidiInput::new failed: {e}"));
                return (status, None);
            }
        };
        let ports = input.ports();
        let Some(port) = ports.into_iter().next() else {
            let status =
                MidiInputStatus::NoDevice("no MIDI input ports on this system".to_string());
            return (status, None);
        };
        let port_name = input
            .port_name(&port)
            .unwrap_or_else(|_| "<unnamed>".to_string());
        let sink = handle.clone();
        let connection = match input.connect(
            &port,
            "kss-live-input",
            move |_timestamp, bytes, _state| {
                if let Some(event) = midi_bytes_to_event(bytes) {
                    sink.push(event);
                }
            },
            (),
        ) {
            Ok(conn) => conn,
            Err(e) => {
                let status = MidiInputStatus::Failed(format!("connect failed: {e}"));
                return (status, None);
            }
        };
        let status = MidiInputStatus::Connected(port_name);
        (
            status.clone(),
            Some(MidiInputSession {
                status,
                connection: Some(connection),
            }),
        )
    }
    #[cfg(not(feature = "midi-input"))]
    {
        let _ = handle;
        let status = MidiInputStatus::Disabled(
            "midir feature not enabled (build with --features midi-input)".to_string(),
        );
        (status, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_note_on_off_and_all_notes_off() {
        assert_eq!(
            midi_bytes_to_event(&[0x90, 60, 100]),
            Some(ControlEvent::NoteOn {
                note: 60,
                velocity: 100,
                offset_frames: 0,
            })
        );
        assert_eq!(
            midi_bytes_to_event(&[0x90, 60, 0]),
            Some(ControlEvent::NoteOff {
                note: 60,
                offset_frames: 0,
            })
        );
        assert_eq!(
            midi_bytes_to_event(&[0x80, 61, 64]),
            Some(ControlEvent::NoteOff {
                note: 61,
                offset_frames: 0,
            })
        );
        assert_eq!(
            midi_bytes_to_event(&[0xB0, 123, 0]),
            Some(ControlEvent::AllNotesOff { offset_frames: 0 })
        );
        assert_eq!(midi_bytes_to_event(&[0xB0, 7, 100]), None);
        assert_eq!(midi_bytes_to_event(&[0xC0, 10]), None);
        assert_eq!(midi_bytes_to_event(&[]), None);
        assert_eq!(midi_bytes_to_event(&[0x90]), None);
    }

    #[test]
    fn start_without_feature_or_device_never_panics() {
        let handle = LiveHandle::new();
        let (status, session) = try_start_midi_input(&handle);
        // 機能無効ビルドでは Disabled、実デバイスがあれば Connected に
        // なり得る。いずれにせよセッション有無と状態が矛盾しないこと。
        match &status {
            MidiInputStatus::Connected(_) => assert!(session.is_some()),
            _ => assert!(session.is_none()),
        }
        assert!(!status.label().is_empty());
        drop(session);
    }

    #[test]
    fn parsed_events_drive_live_handle() {
        let handle = LiveHandle::new();
        let event = midi_bytes_to_event(&[0x9A, 69, 90]).unwrap();
        assert!(handle.push(event));
        assert_eq!(handle.queued(), 1);
    }
}
