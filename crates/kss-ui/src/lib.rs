//! Kernel Sound Studio UI トークン／最小プリミティブ。
//!
//! - [`tokens`]: テーマトークン（純データ、GPUI 非依存でテスト可能）
//! - [`primitives`]: トークンを適用する GPUI 要素（ボタン／ラベル／罫線等）
//!
//! コンテナ契約（`kss-container-api`）はテーマ名だけを参照し、
//! 色の実値はここが所有する。DockArea 本体はシェル
//! （`kss-app`）が `gpui-component` で構築する。

pub mod primitives;
pub mod tokens;

pub use primitives::{
    TextKind, badge, panel_header, panel_surface, separator, text_label, tool_button,
};
pub use tokens::ThemeTokens;
