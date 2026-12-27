//! UI 書体（SIL OFL 1.1）の同梱と GPUI テキストシステムへの登録。
//!
//! - UI / 表示 / タイムコード: Instrument Sans（可変 wdth/wght、400–600）
//! - 和文フォールバック: IBM Plex Sans JP（Regular / Medium / SemiBold）
//! - 数値・コード: JetBrains Mono（可変 wght）
//!
//! 本体は `assets/fonts/` に同梱し、`include_bytes!` で埋め込むため実行時の
//! ファイル配置に依存しない。OFL 本文は書体ごとに `assets/fonts/OFL-*.txt`。
//! 登録失敗・フォント不在でも panic せず、呼び出し側は Noto Sans CJK JP 等
//! のシステムフォールバックで描画を続行する。出典・SHA-256 は
//! `docs/design-system.md` に記録する。旧コンデンス表示書体は v2 で製品表示から
//! 廃止した（OFL 本文・TTF も削除し、パッケージを軽くしている）。

use std::borrow::Cow;
use std::cell::Cell;
use std::sync::Arc;

use gpui::{App, Font, FontFallbacks, FontWeight, TextSystem, font};

use crate::tokens::{
    FONT_FALLBACK_JP, FONT_FALLBACK_MONO, FONT_FALLBACK_UI, FONT_JP, FONT_MONO, FONT_UI,
};

/// Instrument Sans 可変フォント（wdth/wght、400–600）。
pub const INSTRUMENT_SANS_BYTES: &[u8] =
    include_bytes!("../../../assets/fonts/InstrumentSans[wdth,wght].ttf");
/// IBM Plex Sans JP Regular（400）。
pub const IBM_PLEX_REGULAR_BYTES: &[u8] =
    include_bytes!("../../../assets/fonts/IBMPlexSansJP-Regular.ttf");
/// IBM Plex Sans JP Medium（500）。
pub const IBM_PLEX_MEDIUM_BYTES: &[u8] =
    include_bytes!("../../../assets/fonts/IBMPlexSansJP-Medium.ttf");
/// IBM Plex Sans JP SemiBold（600）。
pub const IBM_PLEX_SEMIBOLD_BYTES: &[u8] =
    include_bytes!("../../../assets/fonts/IBMPlexSansJP-SemiBold.ttf");
/// JetBrains Mono 可変フォント（wght）。
pub const JETBRAINS_MONO_BYTES: &[u8] =
    include_bytes!("../../../assets/fonts/JetBrainsMono[wght].ttf");

/// OFL 本文（IBM Plex）。
pub const OFL_IBM_PLEX_TEXT: &str = include_str!("../../../assets/fonts/OFL-IBMPlex.txt");
/// OFL 本文（Instrument Sans）。
pub const OFL_INSTRUMENT_SANS_TEXT: &str =
    include_str!("../../../assets/fonts/OFL-InstrumentSans.txt");
/// OFL 本文（JetBrains Mono）。
pub const OFL_JETBRAINS_MONO_TEXT: &str =
    include_str!("../../../assets/fonts/OFL-JetBrainsMono.txt");

/// SHA-256（`docs/design-system.md` の記録と照合）。
pub const INSTRUMENT_SANS_SHA256: &str =
    "b24f1812584816958afcf22e22d08e44318c5e51651e25d2438efdde389b33b1";
/// SHA-256。
pub const IBM_PLEX_REGULAR_SHA256: &str =
    "372f8bba95f386856ae435dc0e69f08db1cac29bed513d99171a0ae2d307ba2a";
/// SHA-256。
pub const IBM_PLEX_MEDIUM_SHA256: &str =
    "1d09f5e25b19e54b2c55da70de58f9962512c3e07ed7c3e1c9bad77ace5c22e6";
/// SHA-256。
pub const IBM_PLEX_SEMIBOLD_SHA256: &str =
    "5985c29d2d5d444072915cf5874dc80e0a3f5fadbf14a9e3013a03a8fe6d7ff5";
/// SHA-256。
pub const JETBRAINS_MONO_SHA256: &str =
    "48715a42ec242c21e9f02692891e147d022299a52e48d5e413e1a942193ffeda";

/// SHA-256（OFL 本文）。
pub const OFL_INSTRUMENT_SANS_SHA256: &str =
    "9e27a72ed30eb49a08678f6a5d6ed98ec7ba5368f541637ee0683ec9134ef966";
/// SHA-256（OFL 本文）。
pub const OFL_IBM_PLEX_SHA256: &str =
    "7e6b2818edbd8f6a01ae80641cc8f16a51080d08fb4e532be3a0b6f74adb07da";
/// SHA-256（OFL 本文）。
pub const OFL_JETBRAINS_MONO_SHA256: &str =
    "b2fe5e8987594e9ffd1d2ca52a2f5d73eb8335243893c5d6254b5ad69269591d";

thread_local! {
    static REGISTRATION_CACHE: Cell<Option<(usize, bool)>> = const { Cell::new(None) };
}

fn text_system_key(cx: &App) -> usize {
    Arc::as_ptr(cx.text_system()) as usize
}

fn has_all_families(text_system: &TextSystem) -> bool {
    let names = text_system.all_font_names();
    [FONT_UI, FONT_JP, FONT_MONO]
        .iter()
        .all(|family| names.iter().any(|n| n == family))
}

/// UI 書体一式を GPUI テキストシステムへ登録する。
///
/// Instrument Sans・IBM Plex Sans JP・JetBrains Mono の 3 ファミリが
/// 登録済みなら省略して `Ok(true)`。`add_fonts` 失敗は `Err` を返し panic
/// しない。登録後の確認で不足があれば `Ok(false)` を返し、呼び出し側は
/// フォールバックで継続する。
pub fn register_ui_fonts(cx: &mut App) -> Result<bool, String> {
    let key = text_system_key(cx);
    if REGISTRATION_CACHE.with(|c| matches!(c.get(), Some((k, true)) if k == key)) {
        return Ok(true);
    }
    if has_all_families(cx.text_system()) {
        REGISTRATION_CACHE.with(|c| c.set(Some((key, true))));
        return Ok(true);
    }
    cx.text_system()
        .add_fonts(vec![
            Cow::Borrowed(INSTRUMENT_SANS_BYTES),
            Cow::Borrowed(IBM_PLEX_REGULAR_BYTES),
            Cow::Borrowed(IBM_PLEX_MEDIUM_BYTES),
            Cow::Borrowed(IBM_PLEX_SEMIBOLD_BYTES),
            Cow::Borrowed(JETBRAINS_MONO_BYTES),
        ])
        .map_err(|e| e.to_string())?;
    let registered = has_all_families(cx.text_system());
    REGISTRATION_CACHE.with(|c| c.set(Some((key, registered))));
    Ok(registered)
}

fn fallbacks(names: &[&str]) -> Option<FontFallbacks> {
    Some(FontFallbacks::from_fonts(
        names.iter().map(|s| (*s).to_string()).collect(),
    ))
}

/// UI 書体の `Font`（Instrument Sans、和文は IBM Plex Sans JP へフォールバック）。
pub fn ui_font() -> Font {
    let mut f = font(FONT_UI);
    f.fallbacks = fallbacks(&[FONT_JP, FONT_FALLBACK_UI, FONT_FALLBACK_JP, ".SystemUIFont"]);
    f
}

/// 表示・タイムコード書体の `Font`（v2 では Instrument Sans 500）。
pub fn display_font() -> Font {
    let mut f = font(FONT_UI);
    f.weight = FontWeight(500.0);
    f.fallbacks = fallbacks(&[FONT_JP, FONT_FALLBACK_UI, ".SystemUIFont"]);
    f
}

/// 数値・コード書体の `Font`（JetBrains Mono）。
pub fn mono_font() -> Font {
    let mut f = font(FONT_MONO);
    f.fallbacks = fallbacks(&[FONT_FALLBACK_MONO, FONT_JP, FONT_FALLBACK_UI, "monospace"]);
    f
}

/// UI 書体を指定ウェイト（400/500/600）で。
pub fn ui_font_weight(weight: f32) -> Font {
    let mut f = ui_font();
    f.weight = FontWeight(weight);
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_ttf_files_are_present() {
        for (name, bytes) in [
            ("Instrument Sans", INSTRUMENT_SANS_BYTES),
            ("IBMPlex Regular", IBM_PLEX_REGULAR_BYTES),
            ("IBMPlex Medium", IBM_PLEX_MEDIUM_BYTES),
            ("IBMPlex SemiBold", IBM_PLEX_SEMIBOLD_BYTES),
            ("JetBrains Mono", JETBRAINS_MONO_BYTES),
        ] {
            assert!(bytes.len() > 50_000, "{name} too small: {}", bytes.len());
            // TrueType/OpenType の先頭は 0x00010000 または "OTTO" / "true" / "ttcf"。
            let magic = &bytes[..4];
            assert!(
                magic == [0, 1, 0, 0] || magic == b"OTTO" || magic == b"true" || magic == b"ttcf",
                "{name} bad magic: {magic:?}"
            );
        }
    }

    #[test]
    fn ofl_license_texts_are_bundled() {
        for text in [
            OFL_IBM_PLEX_TEXT,
            OFL_INSTRUMENT_SANS_TEXT,
            OFL_JETBRAINS_MONO_TEXT,
        ] {
            assert!(text.contains("SIL OPEN FONT LICENSE"));
            assert!(text.contains("Version 1.1"));
        }
        assert!(OFL_IBM_PLEX_TEXT.contains("IBM"));
        assert!(OFL_INSTRUMENT_SANS_TEXT.contains("Instrument Sans"));
        assert!(OFL_JETBRAINS_MONO_TEXT.contains("JetBrains"));
    }

    #[test]
    fn hashes_are_recorded() {
        for h in [
            INSTRUMENT_SANS_SHA256,
            IBM_PLEX_REGULAR_SHA256,
            IBM_PLEX_MEDIUM_SHA256,
            IBM_PLEX_SEMIBOLD_SHA256,
            JETBRAINS_MONO_SHA256,
            OFL_INSTRUMENT_SANS_SHA256,
            OFL_IBM_PLEX_SHA256,
            OFL_JETBRAINS_MONO_SHA256,
        ] {
            assert_eq!(h.len(), 64);
        }
    }

    #[test]
    fn font_helpers_carry_fallbacks() {
        let ui = ui_font();
        assert_eq!(ui.family.as_ref(), FONT_UI);
        let fallback_list = ui.fallbacks.as_ref().unwrap().fallback_list();
        assert!(fallback_list.iter().any(|n| n == FONT_JP));
        assert!(fallback_list.iter().any(|n| n == FONT_FALLBACK_UI));
        let display = display_font();
        assert_eq!(display.family.as_ref(), FONT_UI);
        assert_eq!(display.weight, FontWeight(500.0));
        assert_eq!(mono_font().family.as_ref(), FONT_MONO);
        assert_eq!(ui_font_weight(500.0).weight, FontWeight(500.0));
        assert_eq!(ui_font_weight(600.0).weight, FontWeight(600.0));
    }
}
