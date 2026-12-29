//! コンテナ／プロファイルのマニフェスト（純データ）。
//!
//! マニフェストは「どのコンテナが、どのパネルとコマンドを寄与し、
//! 初期化時にどの資産（アセット）を必要とするか」を宣言するだけの
//! 静的データである。プロファイル切替と遅延初期化はこの宣言だけを
//! 根拠に行い、GPUI の型は一切現れない（境界の外に漏らさない）。

/// コンテナ ID。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContainerId(pub &'static str);

impl ContainerId {
    /// ID 文字列。
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl std::fmt::Display for ContainerId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

/// 音声編集コンテナ（T5）。
pub const AUDIO_EDITOR: ContainerId = ContainerId("audio-editor");
/// DAW 拡張コンテナ（T6: ピアノロール MIDI 編集＋プラグインホスト＋ビット低減 FX）。
pub const DAW_EDITOR: ContainerId = ContainerId("daw-editor");
/// DAW 拡張コンテナの別名（タスク表記用）。
pub const DAW_CONTAINER: ContainerId = DAW_EDITOR;
/// 譜面コンテナ（T8 で実装。T5 時点は遅延初期化の対象マニフェストのみ）。
pub const SCORE_EDITOR: ContainerId = ContainerId("score-editor");
/// レトロ互換エイリアス（T37: DAW コンテナへ統合済み）。
pub const RETRO_EDITOR: ContainerId = DAW_EDITOR;

/// パネルの寄与先スロット（シェル側の Dock 配置への写像はアプリ層の責務）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelSlot {
    /// 中央キャンバス。
    Center,
    /// 右ドック（インスペクタ）。
    Inspector,
    /// 下部ドック。
    Bottom,
    /// 左ドック。
    Left,
}

impl PanelSlot {
    /// スロット名（安定キー）。
    pub const fn as_str(self) -> &'static str {
        match self {
            PanelSlot::Center => "center",
            PanelSlot::Inspector => "inspector",
            PanelSlot::Bottom => "bottom",
            PanelSlot::Left => "left",
        }
    }
}

/// パネル寄与の宣言。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PanelContribution {
    /// パネル ID（アプリ内で一意）。
    pub panel_id: &'static str,
    /// タブ等に表示するタイトル。
    pub title: &'static str,
    /// 配置先スロット。
    pub slot: PanelSlot,
}

/// コマンド寄与の宣言。ショートカットは文字列キー（例: `"ctrl+z"`）で持ち、
/// 実際のキー割当への変換はシェル（GPUI 層）が行う。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandContribution {
    /// コマンド ID（例: `"audio.undo"`）。
    pub id: &'static str,
    /// 表示名。
    pub title: &'static str,
    /// ショートカット文字列。無ければ `None`。
    pub shortcut: Option<&'static str>,
}

/// コンテナマニフェスト。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContainerManifest {
    /// コンテナ ID。
    pub id: ContainerId,
    /// 表示名。
    pub name: &'static str,
    /// 寄与するパネル。
    pub panels: &'static [PanelContribution],
    /// 寄与するコマンド／ショートカット。
    pub commands: &'static [CommandContribution],
    /// 初期化時に必要とする資産名（フォント・音源等）。
    /// 遅延初期化の確認は「初期化済みコンテナの資産だけがロード済み」ことで行う。
    pub required_assets: &'static [&'static str],
}

const AUDIO_PANELS: &[PanelContribution] = &[
    PanelContribution {
        panel_id: "audio-waveform",
        title: "音声編集",
        slot: PanelSlot::Center,
    },
    PanelContribution {
        panel_id: "audio-inspector",
        title: "リージョン",
        slot: PanelSlot::Inspector,
    },
];

const AUDIO_COMMANDS: &[CommandContribution] = &[
    CommandContribution {
        id: "transport.play",
        title: "再生",
        shortcut: Some("space"),
    },
    CommandContribution {
        id: "transport.stop",
        title: "停止",
        shortcut: Some("ctrl+space"),
    },
    CommandContribution {
        id: "audio.undo",
        title: "元に戻す",
        shortcut: Some("ctrl+z"),
    },
    CommandContribution {
        id: "audio.redo",
        title: "やり直し",
        shortcut: Some("ctrl+shift+z"),
    },
    CommandContribution {
        id: "audio.trim_end",
        title: "末尾をトリム",
        shortcut: None,
    },
    CommandContribution {
        id: "audio.apply_fade",
        title: "フェードを適用",
        shortcut: None,
    },
];

/// 音声編集コンテナのマニフェスト（T5 実装）。
pub const AUDIO_EDITOR_MANIFEST: ContainerManifest = ContainerManifest {
    id: AUDIO_EDITOR,
    name: "Audio Editor",
    panels: AUDIO_PANELS,
    commands: AUDIO_COMMANDS,
    required_assets: &[],
};

const DAW_PANELS: &[PanelContribution] = &[
    PanelContribution {
        panel_id: "daw-timeline",
        title: "タイムライン",
        slot: PanelSlot::Center,
    },
    PanelContribution {
        panel_id: "daw-pattern",
        title: "パターン / SFZ",
        slot: PanelSlot::Center,
    },
    PanelContribution {
        panel_id: "daw-mad",
        title: "音MAD",
        slot: PanelSlot::Center,
    },
    PanelContribution {
        panel_id: "daw-piano-roll",
        title: "ピアノロール",
        slot: PanelSlot::Center,
    },
    PanelContribution {
        panel_id: "daw-mixer",
        title: "ミキサー",
        slot: PanelSlot::Inspector,
    },
    PanelContribution {
        panel_id: "daw-plugin-rack",
        title: "プラグイン",
        slot: PanelSlot::Inspector,
    },
    PanelContribution {
        panel_id: "daw-bit-reduction",
        title: "ビット低減",
        slot: PanelSlot::Bottom,
    },
    PanelContribution {
        panel_id: "daw-keyboard",
        title: "画面鍵盤",
        slot: PanelSlot::Bottom,
    },
];

const DAW_COMMANDS: &[CommandContribution] = &[
    CommandContribution {
        id: "daw.add_track",
        title: "トラック追加",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.delete_track",
        title: "選択トラックを削除",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.toggle_mute",
        title: "選択トラックをミュート切替",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.toggle_solo",
        title: "選択トラックをソロ切替",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.split_region",
        title: "選択リージョンを分割",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.delete_region",
        title: "選択リージョンを削除",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.trim_region_end",
        title: "選択リージョンの末尾をトリム",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.add_note",
        title: "ノート追加",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.delete_note",
        title: "ノート削除",
        shortcut: Some("delete"),
    },
    CommandContribution {
        id: "daw.undo",
        title: "DAW 元に戻す",
        shortcut: Some("ctrl+z"),
    },
    CommandContribution {
        id: "daw.redo",
        title: "DAW やり直し",
        shortcut: Some("ctrl+shift+z"),
    },
    CommandContribution {
        id: "daw.toggle_bit_reduction",
        title: "ビット低減 FX を切替",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.insert_plugin",
        title: "参照プラグインを挿入",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.save_plugin_state",
        title: "プラグイン状態を保存",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.recover_plugin",
        title: "クラッシュしたプラグインを復旧",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.clear_sfz",
        title: "SFZ 音源を解除",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.insert_vst3_plugin",
        title: "VST3 プラグインを読込",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.remove_plugin",
        title: "最後のプラグインを削除",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.set_last_plugin_parameter",
        title: "最後のプラグインのパラメータを設定",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.pattern_clear",
        title: "パターンをクリア",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.pattern_undo",
        title: "パターン Undo",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.pattern_redo",
        title: "パターン Redo",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.pattern_note_up",
        title: "パターン音高を上げる",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.pattern_note_down",
        title: "パターン音高を下げる",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.pattern_velocity_up",
        title: "パターン velocity を上げる",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.pattern_velocity_down",
        title: "パターン velocity を下げる",
        shortcut: None,
    },
    CommandContribution {
        id: "daw.pattern_preview",
        title: "パターンを試聴",
        shortcut: None,
    },
    CommandContribution {
        id: "mad.import_audio",
        title: "音声を読込",
        shortcut: None,
    },
    CommandContribution {
        id: "mad.auto_slice",
        title: "自動スライス",
        shortcut: None,
    },
    CommandContribution {
        id: "mad.add_slice",
        title: "スライスを追加",
        shortcut: None,
    },
    CommandContribution {
        id: "mad.update_slice",
        title: "スライスを更新",
        shortcut: None,
    },
    CommandContribution {
        id: "mad.delete_slice",
        title: "スライスを削除",
        shortcut: None,
    },
    CommandContribution {
        id: "mad.assign_pad",
        title: "パッドへ割り当て",
        shortcut: None,
    },
    CommandContribution {
        id: "mad.select_slice",
        title: "スライスを選択",
        shortcut: None,
    },
    CommandContribution {
        id: "mad.select_step",
        title: "ステップを選択",
        shortcut: None,
    },
    CommandContribution {
        id: "mad.pattern_toggle",
        title: "ステップ ON/OFF",
        shortcut: None,
    },
    CommandContribution {
        id: "mad.pattern_set_slice",
        title: "ステップのスライス設定",
        shortcut: None,
    },
    CommandContribution {
        id: "mad.pattern_set_pitch",
        title: "ステップのピッチ設定",
        shortcut: None,
    },
    CommandContribution {
        id: "mad.pattern_set_velocity",
        title: "ステップのベロシティ設定",
        shortcut: None,
    },
    CommandContribution {
        id: "mad.pattern_set_bpm",
        title: "BPM 設定",
        shortcut: None,
    },
    CommandContribution {
        id: "mad.pattern_clear",
        title: "パターンをクリア",
        shortcut: None,
    },
    CommandContribution {
        id: "mad.preview",
        title: "音MAD を試聴",
        shortcut: None,
    },
    CommandContribution {
        id: "mad.stop",
        title: "音MAD 試聴を停止",
        shortcut: None,
    },
    CommandContribution {
        id: "mad.export_wav",
        title: "音MAD を WAV 書出",
        shortcut: None,
    },
    CommandContribution {
        id: "mad.undo",
        title: "音MAD 元に戻す",
        shortcut: Some("ctrl+z"),
    },
    CommandContribution {
        id: "mad.redo",
        title: "音MAD やり直し",
        shortcut: Some("ctrl+shift+z"),
    },
    // T37: 旧 retro.* コマンドは統合 DAW 状態の互換エイリアス。
    CommandContribution {
        id: "retro.open",
        title: "Retro パターンを開く",
        shortcut: None,
    },
    CommandContribution {
        id: "retro.add_note",
        title: "ノート追加",
        shortcut: None,
    },
    CommandContribution {
        id: "retro.delete_note",
        title: "ノート削除",
        shortcut: Some("delete"),
    },
    CommandContribution {
        id: "retro.undo",
        title: "Retro 元に戻す",
        shortcut: Some("ctrl+z"),
    },
    CommandContribution {
        id: "retro.redo",
        title: "Retro やり直し",
        shortcut: Some("ctrl+shift+z"),
    },
    CommandContribution {
        id: "retro.toggle_bit_reduction",
        title: "ビット低減 FX を切替",
        shortcut: None,
    },
    CommandContribution {
        id: "retro.clear_sfz",
        title: "SFZ 音源を解除",
        shortcut: None,
    },
    CommandContribution {
        id: "retro.pattern_clear",
        title: "パターンをクリア",
        shortcut: None,
    },
    CommandContribution {
        id: "retro.pattern_undo",
        title: "パターン Undo",
        shortcut: None,
    },
    CommandContribution {
        id: "retro.pattern_redo",
        title: "パターン Redo",
        shortcut: None,
    },
    CommandContribution {
        id: "retro.pattern_note_up",
        title: "パターン音高を上げる",
        shortcut: None,
    },
    CommandContribution {
        id: "retro.pattern_note_down",
        title: "パターン音高を下げる",
        shortcut: None,
    },
    CommandContribution {
        id: "retro.pattern_velocity_up",
        title: "パターン velocity を上げる",
        shortcut: None,
    },
    CommandContribution {
        id: "retro.pattern_velocity_down",
        title: "パターン velocity を下げる",
        shortcut: None,
    },
    CommandContribution {
        id: "retro.pattern_preview",
        title: "パターンを試聴",
        shortcut: None,
    },
];

/// DAW 拡張コンテナのマニフェスト（T6 実装）。
pub const DAW_EDITOR_MANIFEST: ContainerManifest = ContainerManifest {
    id: DAW_EDITOR,
    name: "DAW（Retro 統合）",
    panels: DAW_PANELS,
    commands: DAW_COMMANDS,
    required_assets: &["retro-palette"],
};

const SCORE_PANELS: &[PanelContribution] = &[PanelContribution {
    panel_id: "score-view",
    title: "譜面",
    slot: PanelSlot::Center,
}];

const SCORE_COMMANDS: &[CommandContribution] = &[
    CommandContribution {
        id: "score.open",
        title: "譜面を開く",
        shortcut: None,
    },
    CommandContribution {
        id: "score.new",
        title: "新しい譜面",
        shortcut: None,
    },
    CommandContribution {
        id: "score.add_part",
        title: "パートを追加",
        shortcut: None,
    },
    CommandContribution {
        id: "score.remove_part",
        title: "選択パートを削除",
        shortcut: None,
    },
    CommandContribution {
        id: "score.next_part",
        title: "次のパートへ切替",
        shortcut: None,
    },
    CommandContribution {
        id: "score.add_note",
        title: "音符を追加",
        shortcut: Some("n"),
    },
    CommandContribution {
        id: "score.delete_note",
        title: "選択音符を削除",
        shortcut: Some("delete"),
    },
    CommandContribution {
        id: "score.select_prev",
        title: "前の音符を選択",
        shortcut: None,
    },
    CommandContribution {
        id: "score.select_next",
        title: "次の音符を選択",
        shortcut: None,
    },
    CommandContribution {
        id: "score.toggle_rest",
        title: "音符／休符を切替",
        shortcut: Some("r"),
    },
    CommandContribution {
        id: "score.undo",
        title: "譜面の元に戻す",
        shortcut: Some("ctrl+z"),
    },
    CommandContribution {
        id: "score.redo",
        title: "譜面のやり直し",
        shortcut: Some("ctrl+shift+z"),
    },
    CommandContribution {
        id: "score.copy_note",
        title: "選択音符をコピー",
        shortcut: Some("ctrl+c"),
    },
    CommandContribution {
        id: "score.paste_note",
        title: "コピーした音符を貼付け",
        shortcut: Some("ctrl+v"),
    },
    CommandContribution {
        id: "score.add_measure",
        title: "小節を追加",
        shortcut: None,
    },
    CommandContribution {
        id: "score.remove_measure",
        title: "現在の小節を削除",
        shortcut: None,
    },
    CommandContribution {
        id: "score.prev_page",
        title: "前のページ",
        shortcut: Some("pageup"),
    },
    CommandContribution {
        id: "score.next_page",
        title: "次のページ",
        shortcut: Some("pagedown"),
    },
    CommandContribution {
        id: "score.follow_playback",
        title: "再生カーソルへ追従",
        shortcut: None,
    },
    CommandContribution {
        id: "score.nudge_left",
        title: "選択音符を左へ移動",
        shortcut: Some("alt+left"),
    },
    CommandContribution {
        id: "score.nudge_right",
        title: "選択音符を右へ移動",
        shortcut: Some("alt+right"),
    },
    CommandContribution {
        id: "score.move_part_up",
        title: "選択パートを上へ移動",
        shortcut: None,
    },
    CommandContribution {
        id: "score.move_part_down",
        title: "選択パートを下へ移動",
        shortcut: None,
    },
    CommandContribution {
        id: "score.rename_part",
        title: "パート名・略称を編集",
        shortcut: None,
    },
    CommandContribution {
        id: "score.toggle_tie",
        title: "選択音符のタイを切替",
        shortcut: Some("t"),
    },
    CommandContribution {
        id: "score.toggle_slur",
        title: "選択範囲のスラーを切替",
        shortcut: Some("s"),
    },
    CommandContribution {
        id: "score.toggle_note_input",
        title: "キーボード音符入力モード切替",
        shortcut: Some("n"),
    },
    CommandContribution {
        id: "score.pitch_up",
        title: "選択音符の音高を上げる",
        shortcut: Some("up"),
    },
    CommandContribution {
        id: "score.pitch_down",
        title: "選択音符の音高を下げる",
        shortcut: Some("down"),
    },
];

/// 譜面コンテナのマニフェスト（T8 実装）。
///
/// Bravura フォント等の譜面資産はこのコンテナの初期化時にだけ
/// ロードされる。DAW プロファイルでは初期化されないため、
/// 譜面資産もロードされない（受け入れ条件で検証する）。
pub const SCORE_EDITOR_MANIFEST: ContainerManifest = ContainerManifest {
    id: SCORE_EDITOR,
    name: "Score Editor",
    panels: SCORE_PANELS,
    commands: SCORE_COMMANDS,
    required_assets: &["bravura-font", "score-layout"],
};

/// レトロ互換エイリアス（T37: DAW マニフェストへ統合済み）。
pub const RETRO_EDITOR_MANIFEST: ContainerManifest = DAW_EDITOR_MANIFEST;

/// 組込みコンテナの全マニフェスト。
pub const BUILTIN_MANIFESTS: &[&ContainerManifest] = &[
    &AUDIO_EDITOR_MANIFEST,
    &DAW_EDITOR_MANIFEST,
    &SCORE_EDITOR_MANIFEST,
];

/// プロファイル ID。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProfileId {
    /// DAW（音声編集中心）。
    Daw,
    /// 譜面（採譜・記譜中心。音声編集UIは出さない）。
    Score,
    /// 互換エイリアス（T37 で DAW に統合。UI の一覧には出さず DAW として扱う）。
    Retro,
}

impl ProfileId {
    /// 全プロファイル。
    pub const ALL: [ProfileId; 2] = [ProfileId::Daw, ProfileId::Score];

    /// 安定キー（CLI `--profile` の値）。
    pub const fn as_str(self) -> &'static str {
        match self {
            ProfileId::Daw => "daw",
            ProfileId::Score => "score",
            ProfileId::Retro => "retro",
        }
    }

    /// 文字列から引く。未知の文字列は `None`。
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "daw" => Some(ProfileId::Daw),
            "score" => Some(ProfileId::Score),
            "retro" => Some(ProfileId::Retro),
            _ => None,
        }
    }

    /// 正規のプロファイルへ寄せる（Retro は DAW の互換エイリアス）。
    pub const fn canonical(self) -> Self {
        match self {
            ProfileId::Retro => ProfileId::Daw,
            other => other,
        }
    }

    /// このプロファイルのマニフェスト（Retro は DAW マニフェストを返す）。
    pub const fn manifest(self) -> &'static ProfileManifest {
        match self.canonical() {
            ProfileId::Daw => &DAW_PROFILE,
            ProfileId::Score => &SCORE_PROFILE,
            ProfileId::Retro => &DAW_PROFILE,
        }
    }
}

/// プロファイルマニフェスト（どのコンテナが有効かの宣言）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfileManifest {
    /// プロファイル ID。
    pub id: ProfileId,
    /// 表示名。
    pub title: &'static str,
    /// このプロファイルで有効なコンテナ（マニフェスト駆動の根拠）。
    pub containers: &'static [ContainerId],
}

impl ProfileManifest {
    /// コンテナがこのプロファイルに含まれるか。
    pub fn contains(&self, id: ContainerId) -> bool {
        self.containers.contains(&id)
    }
}

/// DAW プロファイル。音声編集＋DAW 拡張（ピアノロール／プラグイン／ビット低減）を初期化対象とする。
pub const DAW_PROFILE: ProfileManifest = ProfileManifest {
    id: ProfileId::Daw,
    title: "DAW",
    containers: &[AUDIO_EDITOR, DAW_EDITOR],
};

/// Score プロファイル。譜面コンテナのみ。
///
/// 音声編集（波形／リージョン）コンテナは含めない。楽譜作成だけを
/// したい人に DAW/MIDI 編集 UI が画面に残ると無駄で使いにくいため。
/// 譜面の再生は将来 T8 で譜面コンテナ側（エンジン経由）で行う前提。
pub const SCORE_PROFILE: ProfileManifest = ProfileManifest {
    id: ProfileId::Score,
    title: "Score",
    containers: &[SCORE_EDITOR],
};

/// Retro 互換エイリアス（T37: DAW プロファイルへ統合済み）。
pub const RETRO_PROFILE: ProfileManifest = DAW_PROFILE;

/// 組込みプロファイル一覧（UI は DAW と Score の 2 つ）。
pub const BUILTIN_PROFILES: &[&ProfileManifest] = &[&DAW_PROFILE, &SCORE_PROFILE];
