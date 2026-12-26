//! コンテナ契約の共有データ（選択／トランスポート／設定／テーマ参照）。
//!
//! これらはシェルとコンテナが共有する「バス」の値であり、すべて
//! 純データ（`kss-core` の時間型を含む）で表す。GPUI の型
//! （`Entity` / `Pixels` / `Rgb` 等）はこの層に現れない。色の実値は
//! `kss-ui` のトークンが持ち、契約側はテーマ名（[`ThemeRef`]）だけを参照する。

use std::collections::BTreeMap;

use kss_core::{ClipId, RegionId, SamplePos, TrackId};

/// 共有選択状態（選択バス）。
///
/// クリップ／ノート／区間などの選択は拡張コンテナ間で共有される。
/// 範囲はサンプル位置の半開区間 `[start, end)`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Selection {
    /// 選択中のトラック。
    pub track_id: Option<TrackId>,
    /// 選択中のクリップ。
    pub clip_id: Option<ClipId>,
    /// 選択中のリージョン。
    pub region_id: Option<RegionId>,
    /// 選択区間（サンプル）。`end >= start` を契約とする。
    pub range: Option<(SamplePos, SamplePos)>,
}

impl Selection {
    /// 空の選択。
    pub const fn empty() -> Self {
        Self {
            track_id: None,
            clip_id: None,
            region_id: None,
            range: None,
        }
    }

    /// 範囲だけを持つ選択。
    pub fn range(start: SamplePos, end: SamplePos) -> Self {
        Self {
            range: Some((start, end)),
            ..Self::empty()
        }
    }

    /// 選択区間長（サンプル）。区間が無ければ 0。
    pub fn range_len(self) -> u64 {
        match self.range {
            Some((start, end)) => (end.get() - start.get()).max(0) as u64,
            None => 0,
        }
    }

    /// 契約（区間の向き）を満たすか。
    pub fn is_valid(self) -> bool {
        match self.range {
            Some((start, end)) => end.get() >= start.get(),
            None => true,
        }
    }
}

/// トランスポートのスナップショット（表示・共有用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransportSnapshot {
    /// 現在位置（サンプル）。
    pub position: SamplePos,
    /// 再生中か。
    pub playing: bool,
    /// ループ範囲（サンプル、半開区間）。
    pub loop_range: Option<(SamplePos, SamplePos)>,
}

impl TransportSnapshot {
    /// 停止・位置 0。
    pub const fn stopped() -> Self {
        Self {
            position: SamplePos::ZERO,
            playing: false,
            loop_range: None,
        }
    }
}

impl Default for TransportSnapshot {
    fn default() -> Self {
        Self::stopped()
    }
}

/// テーマ参照。色そのものは持たず、トークン表（`kss-ui`）へのキーだけを持つ。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ThemeRef(pub &'static str);

impl ThemeRef {
    /// 既定（ダーク）。
    pub const DARK: Self = Self("dark");
    /// ライト。
    pub const LIGHT: Self = Self("light");
    /// レトロ。
    pub const RETRO: Self = Self("retro");

    /// テーマキー。
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl Default for ThemeRef {
    fn default() -> Self {
        Self::DARK
    }
}

/// 文字列値の設定ストア（シェルが所有し、コンテナへ参照として渡す）。
///
/// 型付きの読み出しヘルパーは、パース失敗時に既定値を返す
/// 「落とさない」設計にする（設定ファイルの壊れた1行で落とさない）。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Settings {
    values: BTreeMap<String, String>,
}

impl Settings {
    /// 空の設定。
    pub fn new() -> Self {
        Self {
            values: BTreeMap::new(),
        }
    }

    /// 文字列を設定する。
    pub fn set(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.values.insert(key.into(), value.into());
    }

    /// 文字列を読む（無ければ `None`）。
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    /// 真偽値として読む（パース失敗時は既定値）。
    pub fn get_bool(&self, key: &str, default: bool) -> bool {
        self.values
            .get(key)
            .and_then(|v| v.parse::<bool>().ok())
            .unwrap_or(default)
    }

    /// 浮動小数として読む（パース失敗時は既定値）。
    pub fn get_f64(&self, key: &str, default: f64) -> f64 {
        self.values
            .get(key)
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(default)
    }

    /// 登録キー数。
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// キーが無いか。
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// 全キー＝値の組（ID 順）。
    pub fn iter(&self) -> impl Iterator<Item = (&String, &String)> {
        self.values.iter()
    }
}
