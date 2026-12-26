//! プラグイン形式・ディスクリプタ・状態・イベントの共通型。

use std::fmt;

/// プラグイン形式。CLAP を優先し、VST3 は方針確定後にワーカーアダプタで扱う。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PluginFormat {
    /// CLAP（MIT ヘッダ、プロセス隔離ホスト前提）。
    Clap,
    /// VST3（SDK は GPLv3 / Steinberg デュアルのため方針確定まで未同梱）。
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
}

/// VST3 対応方針。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Vst3Policy {
    /// VST3 SDK は GPLv3 / Steinberg デュアルのため製品同梱せず、ロードを拒否する。
    /// (ADR-0006 の確認待ち。ホスト境界とプロトコルは実装済み。)
    #[default]
    UnsupportedPendingSdkDecision,
    /// ライセンス方針が確定し、隔離ワーカーアダプタを有効化した実験モード。
    EnabledExperimental,
}

impl Vst3Policy {
    /// 理由文字列（UI / エラー用）。
    pub fn reason(&self) -> &'static str {
        match self {
            Vst3Policy::UnsupportedPendingSdkDecision => {
                "VST3 SDK is dual-licensed (GPLv3 / Steinberg) and not bundled; CLAP is preferred and VST3 loading is disabled in this build"
            }
            Vst3Policy::EnabledExperimental => "experimental VST3 worker adapter enabled",
        }
    }

    /// 有効か。
    pub fn allows(&self) -> bool {
        matches!(self, Vst3Policy::EnabledExperimental)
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
