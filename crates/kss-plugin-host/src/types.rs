//! プラグイン形式・ディスクリプタ・状態・イベントの共通型。

use std::fmt;
use std::path::Path;

use crate::error::{PluginError, Result};

/// プラグイン形式。CLAP を優先し、VST3 は方針確定後にワーカーアダプタで扱う。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PluginFormat {
    /// CLAP（MIT ヘッダ、プロセス隔離ホスト前提）。
    Clap,
    /// VST3（外部 C++ ワーカー経由。ADR-0011 を参照）。
    Vst3,
}

impl PluginFormat {
    /// 形式名。
    pub const fn as_str(self) -> &'static str {
        match self {
            PluginFormat::Clap => "clap",
            PluginFormat::Vst3 => "vst3",
        }
    }

    /// 優先度（小さいほど優先）。CLAP を VST3 より優先する。
    pub const fn priority(self) -> u8 {
        match self {
            PluginFormat::Clap => 0,
            PluginFormat::Vst3 => 1,
        }
    }

    /// プロトコル上の形式コード。
    pub const fn code(self) -> u8 {
        match self {
            PluginFormat::Clap => 1,
            PluginFormat::Vst3 => 2,
        }
    }

    /// 形式コードから復元する。
    pub fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(PluginFormat::Clap),
            2 => Some(PluginFormat::Vst3),
            _ => None,
        }
    }
}

impl fmt::Display for PluginFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// プラグインインスタンス ID（ホスト内で一意）。プロセス再起動後も同じ ID を保持する。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PluginId(pub u64);

impl PluginId {
    /// 内部の生値。
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

impl fmt::Display for PluginId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "plugin-{}", self.0)
    }
}

/// プラグインをロードするためのディスクリプタ。
///
/// T6 の CI では実プラグイン配布物に依存しないよう、ビルトインの
/// 決定的な参照プラグイン（[`crate::mock`]）を使う。外部 CLAP ブリッジを
/// 用意した場合も同じワーカー境界・プロトコルで扱える。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginDescriptor {
    /// プラグイン識別子（例: `mock.clap.gain`）。
    pub id: String,
    /// 表示名。
    pub name: String,
    /// 形式（CLAP 優先）。
    pub format: PluginFormat,
    /// 設計上のレイテンシ提示（実際の値はロード時に問い合わせる）。
    pub latency_samples: u32,
}

impl PluginDescriptor {
    /// ディスクリプタを作る。
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        format: PluginFormat,
        latency_samples: u32,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            format,
            latency_samples,
        }
    }

    /// VST3 バンドル／モジュールのパスから VST3 ディスクリプタを作る。
    ///
    /// `id` には正規化済みのパス文字列を設定する。存在しないパスは
    /// [`PluginError::PluginUnavailable`] を返す。`name` が空ならパスの
    /// ファイル名（拡張子なし）を使う。
    pub fn vst3_bundle(path: impl AsRef<Path>, name: impl Into<String>) -> Result<Self> {
        let path = path.as_ref();
        if !path.exists() {
            return Err(PluginError::PluginUnavailable {
                path: path.to_path_buf(),
                message: "VST3 bundle or module path does not exist".into(),
            });
        }
        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let name = name.into();
        let name = if name.is_empty() {
            canonical
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| canonical.to_string_lossy().into_owned())
        } else {
            name
        };
        Ok(Self::new(
            canonical.to_string_lossy().into_owned(),
            name,
            PluginFormat::Vst3,
            0,
        ))
    }
}

/// VST3 対応方針。
///
/// T36（ADR-0011）で VST3 SDK の現行ライセンスが MIT であることと、外部
/// C++ ワーカーによる隔離ロードが整ったため既定で有効にした。明示的に
/// 無効化したい場合は [`Vst3Policy::Disabled`] を設定する。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Vst3Policy {
    /// VST3 を許可する（既定）。
    #[default]
    Enabled,
    /// VST3 を明示的に拒否する（安全策・配布設定向け）。
    Disabled,
    /// 旧称（後方互換）。[`Vst3Policy::Enabled`] と同じく許可する。
    EnabledExperimental,
}

impl Vst3Policy {
    /// 理由文字列（UI / エラー用）。
    pub fn reason(&self) -> &'static str {
        match self {
            Vst3Policy::Enabled => "VST3 worker adapter enabled (default)",
            Vst3Policy::Disabled => {
                "VST3 loading is disabled by policy (Vst3Policy::Disabled); set Vst3Policy::Enabled to use the VST3 worker"
            }
            Vst3Policy::EnabledExperimental => "experimental VST3 worker adapter enabled",
        }
    }

    /// 有効か。
    pub fn allows(&self) -> bool {
        matches!(self, Vst3Policy::Enabled | Vst3Policy::EnabledExperimental)
    }
}

/// ホスト設定。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostConfig {
    /// VST3 対応方針。
    pub vst3_policy: Vst3Policy,
    /// クラッシュ検出時に直前の保存状態から自動復旧するか。
    pub auto_recover: bool,
}

impl Default for HostConfig {
    fn default() -> Self {
        Self {
            vst3_policy: Vst3Policy::default(),
            auto_recover: true,
        }
    }
}

/// プラグインへ渡す MIDI イベント種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginEventKind {
    /// ノートオン。
    NoteOn {
        /// MIDI ノート番号。
        note: u8,
        /// ベロシティ。
        velocity: u8,
    },
    /// ノートオフ。
    NoteOff {
        /// MIDI ノート番号。
        note: u8,
    },
}

/// ブロック内フレーム相対位置を持つプラグインイベント。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PluginEvent {
    /// ブロック先頭からのフレームオフセット。
    pub frame: u32,
    /// イベント種別。
    pub kind: PluginEventKind,
}

/// プラグインのレイテンシ報告（プラグイン単位）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LatencyReport {
    /// プラグインインスタンス。
    pub plugin: PluginId,
    /// 報告されたレイテンシ（サンプル）。
    pub latency_samples: u32,
}
