//! 薄い Rust コア（ヘッドレス、GPUI 非依存）。
//!
//! 担当は ADR-0005 の 3 責務:
//! - 非破壊メディアストア（ハッシュ検証付き、原本不変）— [`media`]
//! - 時間／テンポモデル（サンプル位置を正とし、拍・秒・小節へ双方向変換）— [`time`]
//! - 統一ドキュメントモデル＋コマンド方式 Undo/Redo — [`model`] / [`command`]
//!
//! 実行オーケストレータ（音声グラフ・ジョブ窓口）は後続タスクでこの上に載る。

pub mod command;
pub mod error;
pub mod fileio;
pub mod hash;
pub mod media;
pub mod model;
pub mod project;
pub mod time;

pub use command::{Command, Editor, History};
pub use error::{CoreError, Result};
pub use media::{MediaId, MediaRecord, MediaStore};
pub use model::{
    AutomationLane, AutomationLaneId, AutomationPoint, AutomationPointId, Clip, ClipId, ClipKind,
    Document, Marker, MarkerId, Note, NoteId, Region, RegionId, TRACK_GAIN_DB_MAX,
    TRACK_GAIN_DB_MIN, TRACK_PAN_MAX, TRACK_PAN_MIN, Track, TrackId, validate_gain_db,
    validate_pan,
};
pub use time::{
    BarPosition, MicroBpm, PPQ, SamplePos, SampleRate, TempoEvent, TempoMap, TickPos, TimeSignature,
};

/// アプリケーションの表示名。
pub const APP_NAME: &str = "Kernel Sound Studio";

/// スパイクの固定バージョン表示用文字列。
pub const STACK_VERSIONS: &str = "gpui=0.3.0 / gpui-component=1.1.0";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stack_versions_are_pinned() {
        assert!(STACK_VERSIONS.contains("gpui=0.3.0"));
        assert!(STACK_VERSIONS.contains("gpui-component=1.1.0"));
        assert!(!APP_NAME.is_empty());
    }
}
