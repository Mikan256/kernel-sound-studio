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
    /// SFZ ファイルが指定されていない。
    SfzNotSpecified,
    /// 指定された SFZ ファイルが見つからない。
    SfzNotFound(PathBuf),
    /// 外部 SFZ レンダラ（sfizz_render）が見つからない／利用できない。
    SfzRendererUnavailable(String),
    /// 外部 SFZ レンダラの実行・出力読み取りに失敗した。
    SfzRenderFailed(String),
    /// 音声のデコードに失敗した。
    DecodeFailed(String),
    /// 未対応の音声形式。
    UnsupportedFormat(String),
    /// ffmpeg が見つからない／利用できない。
    FfmpegUnavailable(String),
    /// ffmpeg の実行に失敗した。
    FfmpegFailed(String),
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
            EngineError::SfzNotSpecified => write!(
                f,
                "SFZ file is not specified; select an .sfz instrument before SFZ playback"
            ),
            EngineError::SfzNotFound(path) => {
                write!(f, "SFZ file not found: {}", path.display())
            }
            EngineError::SfzRendererUnavailable(m) => {
                write!(f, "sfizz_render is unavailable: {m}")
            }
            EngineError::SfzRenderFailed(m) => write!(f, "SFZ render failed: {m}"),
            EngineError::DecodeFailed(m) => write!(f, "audio decode failed: {m}"),
            EngineError::UnsupportedFormat(m) => write!(f, "unsupported audio format: {m}"),
            EngineError::FfmpegUnavailable(m) => write!(f, "ffmpeg is unavailable: {m}"),
            EngineError::FfmpegFailed(m) => write!(f, "ffmpeg failed: {m}"),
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
