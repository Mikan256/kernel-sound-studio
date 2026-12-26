//! 純 Rust ヘッドレス譜面レイアウト／記譜整形エンジン（kss-score-layout）。
//!
//! - [`smuel`][]:  SMuFL / Bravura (OFL) のグリフコードと計測表
//! - [`engrave`][]:  音高位置・調号・臨時記号・符幹方向・自動ビームの整形規則
//! - [`layout`][]:  符頭／符幹／ビーム／付点／臨時記号／加線／休符／タイ／スラー／
//!   強弱／歌詞／テキスト、水平スペーシング、段／ページ組み、再生カーソル
//!
//! GPUI には依存せず、`kss-container-score` と `kss-app` の GPUI 層は
//! ここが返す配置データ（[`LayoutResult`]）を描くだけにする。

pub mod engrave;
pub mod layout;
pub mod smuel;

pub use engrave::{
    ClefResolver, accidental_glyph, auto_stem_direction, beam_level, effective_accidental,
    key_alters, key_signature_steps, plan_auto_beams, staff_y_spaces,
};
pub use layout::{
    CurveKind, GlyphRole, LayoutCursor, LayoutOptions, LayoutResult, LineKind, MeasureLayout,
    NoteLayout, PageLayout, PlacedCurve, PlacedGlyph, PlacedLine, PlacedText, SystemLayout,
    SystemPartLayout, TextRole, layout_score,
};
pub use smuel::{
    BRAVURA_FONT_NAME, BRAVURA_GLYPHS, BRAVURA_METRICS_VERSION, BRAVURA_OFL_NOTICE, GlyphMetrics,
    dynamic_glyph, glyph_metrics, notehead_glyph, rest_glyph, time_sig_digit_glyph,
};
