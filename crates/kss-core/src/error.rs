//! kss-core 共通エラー。

use std::fmt;
use std::path::PathBuf;

use crate::media::MediaId;
use crate::model::{
    AutomationLaneId, AutomationPointId, ClipId, MarkerId, NoteId, RegionId, TrackId,
};

/// コアのすべての失敗を表す。
#[derive(Debug)]
pub enum CoreError {
    /// 入力値の検証に失敗した。
    InvalidInput(String),
    /// 同一 ID のエンティティが既に存在する。
    DuplicateId(String),
    /// 参照先エンティティが存在しない（検証済みメッセージを含む）。
    NotFound(String),
    TrackNotFound(TrackId),
    ClipNotFound(ClipId),
    RegionNotFound(RegionId),
    NoteNotFound(NoteId),
    MarkerNotFound(MarkerId),
    AutomationLaneNotFound(AutomationLaneId),
    AutomationPointNotFound(AutomationPointId),
    /// メディアストアに ID が無い。
    MediaNotFound(MediaId),
    /// 再計算したハッシュが記録値と一致しない（原本の破損・改ざん検出）。
    HashMismatch {
        /// 対象メディア。
        media_id: MediaId,
        /// 記録されていた 16 進ハッシュ。
        expected_hex: String,
        /// 再計算した 16 進ハッシュ。
        actual_hex: String,
    },
    /// テンポマップの構築・変更に失敗した。
    InvalidTempo(String),
    /// リージョンのパラメータが不正。
    InvalidRegion(String),
    /// ノートのパラメータが不正、またはノートを置けないクリップ。
    InvalidNote(String),
    /// オートメーションのパラメータが不正。
    InvalidAutomation(String),
    /// 拍子が不正。
    InvalidTimeSignature(String),
    /// Undo 履歴が空。
    NothingToUndo,
    /// Redo 履歴が空。
    NothingToRedo,
    /// ファイル読み込みに失敗した。
    Io {
        /// 読み込もうとしたパス。
        path: PathBuf,
        /// 失敗した I/O エラー。
        source: std::io::Error,
    },
    /// ファイル書き込みに失敗した（書き込み先は破壊しない）。
    WriteIo {
        /// 書き込もうとしたパス。
        path: PathBuf,
        /// 失敗した I/O エラー。
        source: std::io::Error,
    },
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CoreError::InvalidInput(m) => write!(f, "invalid input: {m}"),
            CoreError::DuplicateId(m) => write!(f, "duplicate id: {m}"),
            CoreError::NotFound(m) => write!(f, "not found: {m}"),
            CoreError::TrackNotFound(id) => write!(f, "track {} not found", id.as_u64()),
            CoreError::ClipNotFound(id) => write!(f, "clip {} not found", id.as_u64()),
            CoreError::RegionNotFound(id) => write!(f, "region {} not found", id.as_u64()),
            CoreError::NoteNotFound(id) => write!(f, "note {} not found", id.as_u64()),
            CoreError::MarkerNotFound(id) => write!(f, "marker {} not found", id.as_u64()),
            CoreError::AutomationLaneNotFound(id) => {
                write!(f, "automation lane {} not found", id.as_u64())
            }
            CoreError::AutomationPointNotFound(id) => {
                write!(f, "automation point {} not found", id.as_u64())
            }
            CoreError::MediaNotFound(id) => write!(f, "media {id} not found"),
            CoreError::HashMismatch {
                media_id,
                expected_hex,
                actual_hex,
            } => write!(
                f,
                "hash mismatch for media {media_id}: expected {expected_hex}, got {actual_hex}"
            ),
            CoreError::InvalidTempo(m) => write!(f, "invalid tempo: {m}"),
            CoreError::InvalidRegion(m) => write!(f, "invalid region: {m}"),
            CoreError::InvalidNote(m) => write!(f, "invalid note: {m}"),
            CoreError::InvalidAutomation(m) => write!(f, "invalid automation: {m}"),
            CoreError::InvalidTimeSignature(m) => write!(f, "invalid time signature: {m}"),
            CoreError::NothingToUndo => write!(f, "nothing to undo"),
            CoreError::NothingToRedo => write!(f, "nothing to redo"),
            CoreError::Io { path, source } => {
                write!(f, "failed to read {}: {source}", path.display())
            }
            CoreError::WriteIo { path, source } => {
                write!(f, "failed to write {}: {source}", path.display())
            }
        }
    }
}

impl std::error::Error for CoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            CoreError::Io { source, .. } | CoreError::WriteIo { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// コア操作の戻り値。
pub type Result<T> = std::result::Result<T, CoreError>;
