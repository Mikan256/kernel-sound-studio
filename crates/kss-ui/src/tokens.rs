//! テーマトークン（純データ）。
//!
//! 色は `0xRRGGBB` の整数、寸法は論理ピクセル（f32）で持つ。
//! GPUI への変換は `primitives` 側で行うため、このモジュールは
//! ウィンドウなしで単体テストできる。コンテナ契約は
//! [`kss_container_api::ThemeRef`]（キー）だけを参照し、
//! 実値はここが所有する。

use kss_container_api::ThemeRef;

/// テーマトークン一式。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeTokens {
    /// 画面背景。
    pub background: u32,
    /// パネル面。
    pub surface: u32,
    /// 面の変種（ヘッダー等）。
    pub surface_alt: u32,
    /// 罫線。
    pub border: u32,
    /// 本文テキスト。
    pub text: u32,
    /// 補助テキスト。
    pub text_muted: u32,
    /// アクセント（選択中ボタン・波形）。
    pub accent: u32,
    /// 選択区間の面。
    pub selection: u32,
    /// 再生位置。
    pub playhead: u32,
    /// 危険・エラー。
    pub danger: u32,
    /// 成功。
    pub success: u32,
    /// 余白（極小）。
    pub spacing_xs: f32,
    /// 余白（小）。
    pub spacing_sm: f32,
    /// 余白（中）。
    pub spacing_md: f32,
    /// 余白（大）。
    pub spacing_lg: f32,
    /// 角丸。
    pub radius: f32,
    /// 本文フォントサイズ。
    pub font_size: f32,
    /// 小フォントサイズ。
    pub font_size_sm: f32,
    /// 見出しフォントサイズ。
    pub font_size_title: f32,
}

impl ThemeTokens {
    /// ダークテーマ（既定）。
    pub const fn dark() -> Self {
        Self {
            background: 0x11131a,
            surface: 0x1b1e28,
            surface_alt: 0x232836,
            border: 0x333a4d,
            text: 0xe8eaf2,
            text_muted: 0x9aa3b8,
            accent: 0x66d9ef,
            selection: 0x2c4a73,
            playhead: 0xffb86b,
            danger: 0xff6b6b,
            success: 0x7ee2a0,
            spacing_xs: 4.0,
            spacing_sm: 8.0,
            spacing_md: 12.0,
            spacing_lg: 16.0,
            radius: 6.0,
            font_size: 13.0,
            font_size_sm: 11.0,
            font_size_title: 15.0,
        }
    }

    /// ライトテーマ。
    pub const fn light() -> Self {
        Self {
            background: 0xf2f3f7,
            surface: 0xffffff,
            surface_alt: 0xe7eaf2,
            border: 0xc9cfdd,
            text: 0x1c2030,
            text_muted: 0x66708a,
            accent: 0x0e7fa8,
            selection: 0xbfd9ee,
            playhead: 0xd97706,
            danger: 0xd23b3b,
            success: 0x1d8f4e,
            spacing_xs: 4.0,
            spacing_sm: 8.0,
            spacing_md: 12.0,
            spacing_lg: 16.0,
            radius: 6.0,
            font_size: 13.0,
            font_size_sm: 11.0,
            font_size_title: 15.0,
        }
    }

    /// レトロテーマ（アンバー基調）。
    pub const fn retro() -> Self {
        Self {
            background: 0x140f0a,
            surface: 0x241a10,
            surface_alt: 0x30220f,
            border: 0x6b4a1f,
            text: 0xffd9a0,
            text_muted: 0xb08d57,
            accent: 0xffb340,
            selection: 0x5c3d14,
            playhead: 0x7ee787,
            danger: 0xff7b72,
            success: 0x7ee787,
            spacing_xs: 4.0,
            spacing_sm: 8.0,
            spacing_md: 12.0,
            spacing_lg: 16.0,
            radius: 3.0,
            font_size: 13.0,
            font_size_sm: 11.0,
            font_size_title: 15.0,
        }
    }

    /// テーマ参照から引く。未知キーはダークへフォールバックする。
    pub fn for_theme(theme: ThemeRef) -> Self {
        match theme.as_str() {
            "light" => Self::light(),
            "retro" => Self::retro(),
            _ => Self::dark(),
        }
    }
}

impl Default for ThemeTokens {
    fn default() -> Self {
        Self::dark()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_ref_selects_palette_and_unknown_falls_back() {
        assert_eq!(ThemeTokens::for_theme(ThemeRef::DARK), ThemeTokens::dark());
        assert_eq!(
            ThemeTokens::for_theme(ThemeRef::LIGHT),
            ThemeTokens::light()
        );
        assert_eq!(
            ThemeTokens::for_theme(ThemeRef::RETRO),
            ThemeTokens::retro()
        );
        assert_eq!(
            ThemeTokens::for_theme(ThemeRef("no-such-theme")),
            ThemeTokens::dark()
        );
    }

    #[test]
    fn palettes_differ_and_spacing_is_ordered() {
        assert_ne!(
            ThemeTokens::dark().background,
            ThemeTokens::light().background
        );
        assert_ne!(ThemeTokens::dark().accent, ThemeTokens::retro().accent);
        let t = ThemeTokens::dark();
        assert!(t.spacing_xs < t.spacing_sm && t.spacing_sm < t.spacing_md);
        assert!(t.spacing_md < t.spacing_lg);
        assert!(t.radius > 0.0 && t.font_size_sm < t.font_size);
        assert!(t.font_size < t.font_size_title);
    }
}
