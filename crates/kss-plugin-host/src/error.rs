//! プラグインホストのエラー型。

use std::fmt;
use std::path::PathBuf;

use crate::types::{PluginFormat, PluginId};

/// プラグインホスト操作の失敗。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginError {
    /// 引数・プラグイン状態が不正。
    InvalidInput(String),
    /// 形式がホスト方針で許可されていない（例: VST3 SDK 未同梱）。
    UnsupportedFormat {
        /// 対象形式。
        format: PluginFormat,
        /// 理由（方針を含む）。
        reason: String,
    },
    /// 指定 ID のプラグインインスタンスが存在しない。
    UnknownPlugin(PluginId),
    /// プラグイン本体（VST3 バンドル等）が見つからない／利用できない。
    PluginUnavailable {
        /// 対象パス。
        path: PathBuf,
        /// 詳細理由。
        message: String,
    },
    /// ワーカープロセスの起動に失敗した。
    WorkerLaunch {
        /// 実行ファイルパス。
        path: PathBuf,
        /// 起動失敗理由。
        message: String,
    },
    /// ワーカープロセスがクラッシュ／切断した。
    WorkerCrashed {
        /// 対象プラグイン。
        plugin: PluginId,
        /// 切断・終了の詳細。
        detail: String,
    },
    /// ワーカーとのプロトコルが壊れている。
    WorkerProtocol(String),
    /// プラグイン状態の保存／復元に失敗した。
    State(String),
    /// プラグインエディタ（IPlugView / X11 埋め込み）を開閉できない。
    EditorUnavailable(String),
}

impl fmt::Display for PluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PluginError::InvalidInput(m) => write!(f, "invalid input: {m}"),
            PluginError::UnsupportedFormat { format, reason } => {
                write!(f, "unsupported plugin format {}: {reason}", format.as_str())
            }
            PluginError::UnknownPlugin(id) => write!(f, "unknown plugin instance {}", id.as_u64()),
            PluginError::PluginUnavailable { path, message } => {
                write!(f, "plugin unavailable at {}: {message}", path.display())
            }
            PluginError::WorkerLaunch { path, message } => {
                write!(
                    f,
                    "failed to launch plugin worker {}: {message}",
                    path.display()
                )
            }
            PluginError::WorkerCrashed { plugin, detail } => {
                write!(f, "plugin worker for {} crashed: {detail}", plugin.as_u64())
            }
            PluginError::WorkerProtocol(m) => write!(f, "plugin worker protocol error: {m}"),
            PluginError::State(m) => write!(f, "plugin state error: {m}"),
            PluginError::EditorUnavailable(m) => write!(f, "plugin editor error: {m}"),
        }
    }
}

impl std::error::Error for PluginError {}

/// 結果型。
pub type Result<T> = std::result::Result<T, PluginError>;
