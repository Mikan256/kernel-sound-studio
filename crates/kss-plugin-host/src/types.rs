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

/// プラグインパラメータ 1 件（VST3 の `ParameterInfo` 相当）。
#[derive(Debug, Clone, PartialEq)]
pub struct PluginParameterInfo {
    /// パラメータ ID。
    pub id: u32,
    /// 表示名。
    pub title: String,
    /// 短縮表示名。
    pub short_title: String,
    /// 単位。
    pub units: String,
    /// ステップ数（連続値は負値、VST3 では -1 等）。
    pub step_count: i32,
    /// 既定の正規化値（0..=1）。
    pub default_normalized: f64,
    /// 現在の正規化値（0..=1）。
    pub current_normalized: f64,
    /// VST3 `ParameterInfo::flags` の生ビット値。
    pub flags: u32,
}

impl PluginParameterInfo {
    /// オートメーション可能（VST3 `kCanAutomate`）。
    pub const FLAG_CAN_AUTOMATE: u32 = 1 << 0;
    /// 読み取り専用（`kIsReadOnly`）。
    pub const FLAG_IS_READ_ONLY: u32 = 1 << 1;
    /// ラップアラウンド（`kIsWrapAround`）。
    pub const FLAG_IS_WRAP_AROUND: u32 = 1 << 2;
    /// リスト表示（`kIsList`）。
    pub const FLAG_IS_LIST: u32 = 1 << 3;
    /// 非表示（`kIsHidden`）。
    pub const FLAG_IS_HIDDEN: u32 = 1 << 4;
    /// プログラムチェンジ用（`kIsProgramChange`）。
    pub const FLAG_IS_PROGRAM_CHANGE: u32 = 1 << 15;
    /// バイパス用（`kIsBypass`）。
    pub const FLAG_IS_BYPASS: u32 = 1 << 16;

    /// オートメーション可能か。
    pub fn can_automate(&self) -> bool {
        self.flags & Self::FLAG_CAN_AUTOMATE != 0
    }
    /// 読み取り専用か。
    pub fn is_read_only(&self) -> bool {
        self.flags & Self::FLAG_IS_READ_ONLY != 0
    }
    /// ラップアラウンドするか。
    pub fn is_wrap_around(&self) -> bool {
        self.flags & Self::FLAG_IS_WRAP_AROUND != 0
    }
    /// リスト型か。
    pub fn is_list(&self) -> bool {
        self.flags & Self::FLAG_IS_LIST != 0
    }
    /// 非表示か。
    pub fn is_hidden(&self) -> bool {
        self.flags & Self::FLAG_IS_HIDDEN != 0
    }
    /// プログラムチェンジ用か。
    pub fn is_program_change(&self) -> bool {
        self.flags & Self::FLAG_IS_PROGRAM_CHANGE != 0
    }
    /// バイパス用か。
    pub fn is_bypass(&self) -> bool {
        self.flags & Self::FLAG_IS_BYPASS != 0
    }
}

/// VST3 のユニット情報（`UnitInfo` 相当）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginUnitInfo {
    /// ユニット ID。
    pub id: i32,
    /// 親ユニット ID（-1 はルート/親なし）。
    pub parent_id: i32,
    /// ユニット名。
    pub name: String,
    /// 関連プログラムリスト ID（-1 はプログラムなし）。
    pub program_list_id: i32,
}

/// プログラム 1 件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginProgram {
    /// プログラムリスト内のインデックス。
    pub index: i32,
    /// プログラム名。
    pub name: String,
}

/// プログラムリスト 1 件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginProgramList {
    /// リスト ID。
    pub id: i32,
    /// リスト名。
    pub name: String,
    /// プログラム一覧。
    pub programs: Vec<PluginProgram>,
}

/// プラグインのユニット／プログラム一覧（VST3 `IUnitInfo` 由来）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PluginProgramsInfo {
    /// ユニット一覧。
    pub units: Vec<PluginUnitInfo>,
    /// プログラムリスト一覧（未対応プラグインでは空）。
    pub lists: Vec<PluginProgramList>,
}

/// オーディオバス 1 本の情報。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginBusInfo {
    /// バスインデックス。
    pub index: u32,
    /// バス名。
    pub name: String,
    /// チャンネル数。
    pub channels: u32,
    /// VST3 `BusInfo::busType`（0 = main, 1 = aux）。
    pub bus_type: u32,
    /// VST3 `BusInfo::flags` の生ビット値。
    pub flags: u32,
    /// スピーカーアレンジメント（VST3 `SpeakerArrangement` の生ビット値）。
    pub speaker_arrangement: u64,
    /// 入力バスなら `true`、出力なら `false`。
    pub is_input: bool,
}

impl PluginBusInfo {
    /// 既定でアクティブなバス（`kDefaultActive`）。
    pub const FLAG_DEFAULT_ACTIVE: u32 = 1 << 0;
    /// コントロールボルテージバス（`kIsControlVoltage`）。
    pub const FLAG_IS_CONTROL_VOLTAGE: u32 = 1 << 1;

    /// 既定でアクティブか。
    pub fn is_default_active(&self) -> bool {
        self.flags & Self::FLAG_DEFAULT_ACTIVE != 0
    }
    /// コントロールボルテージバスか。
    pub fn is_control_voltage(&self) -> bool {
        self.flags & Self::FLAG_IS_CONTROL_VOLTAGE != 0
    }
    /// メインバスか（aux でない）。
    pub fn is_main(&self) -> bool {
        self.bus_type == 0
    }
}

/// プラグインのオーディオバス構成。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PluginBusLayout {
    /// 入力バス一覧。
    pub inputs: Vec<PluginBusInfo>,
    /// 出力バス一覧。
    pub outputs: Vec<PluginBusInfo>,
}

impl PluginBusLayout {
    /// 複数出力バスを持つか。
    pub fn is_multi_output(&self) -> bool {
        self.outputs.len() > 1
    }
    /// 出力バスの合計チャンネル数。
    pub fn total_output_channels(&self) -> u32 {
        self.outputs.iter().map(|b| b.channels).sum()
    }
}
