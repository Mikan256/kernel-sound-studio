//! 共通エンジンのエラー型。

use std::fmt;
use std::path::PathBuf;

use kss_core::CoreError;

/// エンジンの失敗。
#[derive(Debug)]
pub enum EngineError {
    /// 呼び出し引数・パラメータが不正。
    InvalidInput(String),
    /// WAV の解析・エンコードに失敗した。
    InvalidWav(String),
    /// ファイル I/O に失敗した。
    Io {
        /// 対象パス。
        path: PathBuf,
        /// 元の I/O エラー。
        source: std::io::Error,
    },
    /// コア側の検証エラー。
    Core(CoreError),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EngineError::InvalidInput(m) => write!(f, "invalid input: {m}"),
            EngineError::InvalidWav(m) => write!(f, "invalid WAV: {m}"),
            EngineError::Io { path, source } => {
                write!(f, "I/O error on {}: {source}", path.display())
            }
            EngineError::Core(e) => write!(f, "core error: {e}"),
        }
    }
}

impl std::error::Error for EngineError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            EngineError::Io { source, .. } => Some(source),
            EngineError::Core(e) => Some(e),
            _ => None,
        }
    }
}

impl From<CoreError> for EngineError {
    fn from(value: CoreError) -> Self {
        EngineError::Core(value)
    }
}

/// エンジン操作の戻り値。
pub type Result<T> = std::result::Result<T, EngineError>;
