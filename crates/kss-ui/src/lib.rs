//! Kernel Sound Studio UI トークン／最小プリミティブ。
//!
//! - [`tokens`]: テーマトークン（純データ、GPUI 非依存でテスト可能）
//! - [`fonts`]: 同梱書体（Instrument Sans / IBM Plex Sans JP / JetBrains Mono）
//! - [`primitives`]: トークンを適用する GPUI 要素（ボタン／ラベル／罫線等）
//!
//! コンテナ契約（`kss-container-api`）はテーマ名だけを参照し、
//! 色の実値はここが所有する。DockArea 本体はシェル
//! （`kss-app`）が `gpui-component` で構築する。

pub mod fonts;
pub mod primitives;
pub mod tokens;

pub use fonts::{display_font, mono_font, register_ui_fonts, ui_font, ui_font_weight};
pub use primitives::{
    BannerKind, ButtonVariant, IconKind, KeySpec, TextKind, badge, banner, button_colors,
    compact_icon_tool_button, compact_tool_button, compact_tool_button_disabled,
    compact_tool_button_dyn, disabled_tool_button, empty_state, empty_state_with_actions,
    error_card, fader, icon_canvas, icon_tool_button, key_colors, keyboard, keyboard_key,
    mix_color, panel_header, panel_surface, primary_icon_tool_button, primary_tool_button,
    progress_bar, separator, tab, text_label, tool_button, toolbar_row,
};
pub use tokens::{
    DEFAULT_SAMPLE_RATE, FONT_DISPLAY, FONT_FALLBACK_JP, FONT_FALLBACK_MONO, FONT_FALLBACK_UI,
    FONT_JP, FONT_MONO, FONT_UI, MotionTokens, ThemeTokens, contrast_ratio, dimensions, elevation,
    relative_luminance,
};
