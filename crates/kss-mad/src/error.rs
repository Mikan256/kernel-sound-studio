//! 音MAD モデル共通エラー。

use std::fmt;

use kss_core::{CoreError, MediaId};
use kss_engine::EngineError;

/// 音MAD モデル・状態・JSON の失敗。
#[derive(Debug)]
pub enum MadError {
    /// 入力値の検証に失敗した（状態は変更されない）。
    InvalidInput(String),
    /// スライス ID の重複。
    DuplicateId(String),
    /// 参照先スライスが存在しない。
    SliceNotFound(String),
    /// 参照先メディアが存在しない。
    MediaNotFound(MediaId),
    /// Undo する履歴がない。
    NothingToUndo,
    /// Redo する履歴がない。
    NothingToRedo,
    /// 音声デコード・合成・書出の失敗。
    Engine(EngineError),
    /// kss-core のエラー。
    Core(CoreError),
}

impl fmt::Display for MadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MadError::InvalidInput(m) => write!(f, "invalid input: {m}"),
            MadError::DuplicateId(m) => write!(f, "duplicate id: {m}"),
            MadError::SliceNotFound(m) => write!(f, "slice not found: {m}"),
            MadError::MediaNotFound(id) => write!(f, "media {id} not found"),
            MadError::NothingToUndo => write!(f, "nothing to undo"),
            MadError::NothingToRedo => write!(f, "nothing to redo"),
            MadError::Engine(e) => write!(f, "{e}"),
            MadError::Core(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for MadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            MadError::Engine(e) => Some(e),
            MadError::Core(e) => Some(e),
            _ => None,
        }
    }
}

impl From<EngineError> for MadError {
    fn from(e: EngineError) -> Self {
        MadError::Engine(e)
    }
}

impl From<CoreError> for MadError {
    fn from(e: CoreError) -> Self {
        MadError::Core(e)
    }
}

/// 音MAD 操作の戻り値。
pub type Result<T> = std::result::Result<T, MadError>;
