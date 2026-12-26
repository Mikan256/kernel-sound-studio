//! 譜面モデル共通エラー。

use std::fmt;

use kss_core::CoreError;

use crate::model::{DirectionId, MeasureId, PartId, ScoreNoteId, StaffAttributesId};

/// 譜面モデルのすべての失敗を表す。
#[derive(Debug)]
pub enum ScoreError {
    /// 入力値の検証に失敗した。
    InvalidInput(String),
    /// 同一 ID のエンティティが既に存在する。
    DuplicateId(String),
    /// 参照先エンティティが存在しない。
    NotFound(String),
    PartNotFound(PartId),
    MeasureNotFound(MeasureId),
    NoteNotFound(ScoreNoteId),
    DirectionNotFound(DirectionId),
    AttributesNotFound(StaffAttributesId),
    /// 拍子が不正（内部は kss-core の検証結果を含む）。
    InvalidTimeSignature(String),
    /// ノートのパラメータが不正。
    InvalidNote(String),
    /// Undo 履歴が空。
    NothingToUndo,
    /// Redo 履歴が空。
    NothingToRedo,
    /// kss-core（時間モデル等）のエラー。
    Core(CoreError),
}

impl fmt::Display for ScoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScoreError::InvalidInput(m) => write!(f, "invalid input: {m}"),
            ScoreError::DuplicateId(m) => write!(f, "duplicate id: {m}"),
            ScoreError::NotFound(m) => write!(f, "not found: {m}"),
            ScoreError::PartNotFound(id) => write!(f, "part {} not found", id.as_u64()),
            ScoreError::MeasureNotFound(id) => write!(f, "measure {} not found", id.as_u64()),
            ScoreError::NoteNotFound(id) => write!(f, "score note {} not found", id.as_u64()),
            ScoreError::DirectionNotFound(id) => {
                write!(f, "direction {} not found", id.as_u64())
            }
            ScoreError::AttributesNotFound(id) => {
                write!(f, "staff attributes {} not found", id.as_u64())
            }
            ScoreError::InvalidTimeSignature(m) => write!(f, "invalid time signature: {m}"),
            ScoreError::InvalidNote(m) => write!(f, "invalid note: {m}"),
            ScoreError::NothingToUndo => write!(f, "nothing to undo"),
            ScoreError::NothingToRedo => write!(f, "nothing to redo"),
            ScoreError::Core(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ScoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ScoreError::Core(e) => Some(e),
            _ => None,
        }
    }
}

impl From<CoreError> for ScoreError {
    fn from(e: CoreError) -> Self {
        ScoreError::Core(e)
    }
}

/// 譜面モデル操作の戻り値。
pub type Result<T> = std::result::Result<T, ScoreError>;
