//! テーマトークン（純データ）。
//!
//! 色は `0xRRGGBB` の整数、寸法は論理ピクセル（f32）で持つ。
//! GPUI への変換は `primitives` 側で行うため、このモジュールは
//! ウィンドウなしで単体テストできる。コンテナ契約は
//! [`kss_container_api::ThemeRef`]（キー）だけを参照し、
//! 実値はここが所有する。
//!
//! T29（A Console）で oxide-amber パレットへ刷新した。既存フィールド名は
//! 互換を保ち、新トークン（accent_soft / on_accent / warn / info /
//! series-1..6 / key-white / key-black / モーション等）を追加している。

use std::time::Duration;

use kss_container_api::ThemeRef;

/// UI 書体（同梱、OFL）。
pub const FONT_UI: &str = "IBM Plex Sans JP";
/// 表示・タイムコード書体（同梱、OFL）。
pub const FONT_DISPLAY: &str = "Barlow Condensed";
/// 数値・コード書体（同梱、OFL）。
pub const FONT_MONO: &str = "JetBrains Mono";
/// 和文フォールバック（ローカル導入済み想定）。
pub const FONT_FALLBACK_UI: &str = "Noto Sans CJK JP";
/// 和文追加フォールバック。
pub const FONT_FALLBACK_JP: &str = "Noto Sans JP";
/// mono フォールバック。
pub const FONT_FALLBACK_MONO: &str = "Noto Sans Mono CJK JP";

/// 東京の既定サンプルレート（タイムコード表示の基準）。
pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;

/// A Console の主要寸法（論理 px）。
pub mod dimensions {
    /// トップバー高。
    pub const TOPBAR_HEIGHT: f32 = 44.0;
    /// インスペクタ幅。
    pub const INSPECTOR_WIDTH: f32 = 296.0;
    /// 中央領域の最小幅。
    pub const CENTER_MIN_WIDTH: f32 = 520.0;
    /// 下部トレイ高（パネル実高は 160）。
    pub const BOTTOM_TRAY_HEIGHT: f32 = 168.0;
    /// フッター高。
    pub const FOOTER_HEIGHT: f32 = 24.0;
    /// パネル見出し高。
    pub const PANEL_HEADER_HEIGHT: f32 = 34.0;
    /// ツールバー高。
    pub const TOOLBAR_HEIGHT: f32 = 36.0;
    /// タイムライン左のトラック列幅。
    pub const TIMELINE_TRACK_HEADER_WIDTH: f32 = 168.0;
    /// タイムラインのルーラー高。
    pub const TIMELINE_RULER_HEIGHT: f32 = 24.0;
    /// 通常ボタン高。
    pub const BUTTON_HEIGHT: f32 = 30.0;
    /// ツールバーボタン高。
    pub const TOOLBAR_BUTTON_HEIGHT: f32 = 26.0;
    /// 補助トグル高（M/S 等）。
    pub const TOGGLE_HEIGHT: f32 = 24.0;
    /// フィールド高。
    pub const FIELD_HEIGHT: f32 = 30.0;
    /// Score パートレール幅。
    pub const SCORE_PART_RAIL_WIDTH: f32 = 196.0;
    /// Score 音符パレット高。
    pub const NOTE_PALETTE_HEIGHT: f32 = 58.0;
    /// バナー高。
    pub const BANNER_HEIGHT: f32 = 40.0;
    /// 画面鍵盤の白鍵高。
    pub const KEY_WHITE_HEIGHT: f32 = 104.0;
    /// 画面鍵盤の黒鍵高。
    pub const KEY_BLACK_HEIGHT: f32 = 64.0;
}

/// モーショントークン（§5.4）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionTokens {
    /// micro 遷移（hover / press / banner退場 / theme切替）。
    pub duration_micro: Duration,
    /// small 遷移（タブ / バナー入場）。
    pub duration_small: Duration,
    /// large 遷移（パネル / ドロワー開）。
    pub duration_large: Duration,
    /// xl 遷移（将来の大きい演出）。
    pub duration_xl: Duration,
    /// ease-out `cubic-bezier(.2,.8,.2,1)`。
    pub ease_out: [f32; 4],
    /// ease-in `cubic-bezier(.4,0,1,1)`。
    pub ease_in: [f32; 4],
    /// ease-inout `cubic-bezier(.65,0,.35,1)`。
    pub ease_inout: [f32; 4],
}

impl MotionTokens {
    /// 既定のモーション値。
    pub const DEFAULT: Self = Self {
        duration_micro: Duration::from_millis(120),
        duration_small: Duration::from_millis(200),
        duration_large: Duration::from_millis(300),
        duration_xl: Duration::from_millis(450),
        ease_out: [0.2, 0.8, 0.2, 1.0],
        ease_in: [0.4, 0.0, 1.0, 1.0],
        ease_inout: [0.65, 0.0, 0.35, 1.0],
    };
}

impl Default for MotionTokens {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// テーマトークン一式。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeTokens {
    /// 画面背景（`--bg`）。
    pub background: u32,
    /// パネル面（`--surface`）。
    pub surface: u32,
    /// 面の変種・押上面（`--raised`）。
    pub surface_alt: u32,
    /// 罫線（`--line`）。
    pub border: u32,
    /// 本文テキスト（`--text`）。
    pub text: u32,
    /// 補助テキスト（`--muted`）。
    pub text_muted: u32,
    /// アクセント（`--accent`、信号・選択・フォーカス）。
    pub accent: u32,
    /// 選択区間の面（旧 selection、`--accent-soft`）。
    pub selection: u32,
    /// 再生位置（`--playhead` = `--text`。形状で識別）。
    pub playhead: u32,
    /// 危険・エラー（`--danger`）。
    pub danger: u32,
    /// 成功（旧 success、`--ok`）。
    pub success: u32,
    /// 選択面・ホバー選択（`--accent-soft`）。
    pub accent_soft: u32,
    /// accent 面上の文字（`--on-accent`）。
    pub on_accent: u32,
    /// 警告（`--warn`）。
    pub warn: u32,
    /// 情報（`--info`）。
    pub info: u32,
    /// フォーカスリング色（`--focus` = accent）。
    pub focus: u32,
    /// series 1..6（トラック区別用）。色だけに意味を依存しない。
    pub series: [u32; 6],
    /// 画面鍵盤の白鍵。
    pub key_white: u32,
    /// 画面鍵盤の黒鍵。
    pub key_black: u32,
    /// 余白（極小、`--sp-1`）。
    pub spacing_xs: f32,
    /// 余白（小、`--sp-3`）。
    pub spacing_sm: f32,
    /// 余白（中、`--sp-4`）。
    pub spacing_md: f32,
    /// 余白（大、`--sp-5`。旧 16 から 18 へ）。
    pub spacing_lg: f32,
    /// 追加余白 `--sp-2`（6px）。
    pub space_2: f32,
    /// 追加余白 `--sp-6`（24px）。
    pub space_6: f32,
    /// 追加余白 `--sp-7`（36px）。
    pub space_7: f32,
    /// 追加余白 `--sp-8`（48px）。
    pub space_8: f32,
    /// 角丸（コントロール、`--radius-s` = 4px）。
    pub radius: f32,
    /// パネル・セグメント容器用角丸（`--radius-m` = 8px）。
    pub radius_panel: f32,
    /// オーバーレイ・モーダル用角丸（`--radius-l` = 13px）。
    pub radius_overlay: f32,
    /// 本文フォントサイズ（`--fs-s` = 13px）。
    pub font_size: f32,
    /// 小フォントサイズ（`--fs-xs` = 11px）。
    pub font_size_sm: f32,
    /// 極小ラベルサイズ（`--fs-2xs` = 11px）。
    pub font_size_2xs: f32,
    /// 見出しフォントサイズ（`--fs-m` = 15.5px）。
    pub font_size_title: f32,
    /// `--fs-l`（18.5px）。
    pub font_size_l: f32,
    /// `--fs-xl`（22.5px）。
    pub font_size_xl: f32,
    /// `--fs-2xl`（27px、タイムコード）。
    pub font_size_2xl: f32,
    /// モーショントークン。
    pub motion: MotionTokens,
}

impl ThemeTokens {
    /// ダークテーマ（既定、oxide-amber）。
    pub const fn dark() -> Self {
        Self {
            background: 0x120f0b,
            surface: 0x16130f,
            surface_alt: 0x1b1813,
            border: 0x27231e,
            text: 0xe6e0d9,
            text_muted: 0xa49d94,
            accent: 0xd1a255,
            selection: 0x2e220d,
            playhead: 0xe6e0d9,
            danger: 0xed8c81,
            success: 0x7fbc8c,
            accent_soft: 0x2e220d,
            on_accent: 0x000000,
            warn: 0xd0a261,
            info: 0x71b4db,
            focus: 0xd1a255,
            series: [0xd7ac69, 0x44abc2, 0xe69aba, 0x86a866, 0x99b2f4, 0xce8767],
            key_white: 0xe8dccb,
            key_black: 0x1c1711,
            spacing_xs: 4.0,
            spacing_sm: 8.0,
            spacing_md: 12.0,
            spacing_lg: 18.0,
            space_2: 6.0,
            space_6: 24.0,
            space_7: 36.0,
            space_8: 48.0,
            radius: 4.0,
            radius_panel: 8.0,
            radius_overlay: 13.0,
            font_size: 13.0,
            font_size_sm: 11.0,
            font_size_2xs: 11.0,
            font_size_title: 15.5,
            font_size_l: 18.5,
            font_size_xl: 22.5,
            font_size_2xl: 27.0,
            motion: MotionTokens::DEFAULT,
        }
    }

    /// ライトテーマ。
    pub const fn light() -> Self {
        Self {
            background: 0xf7f3ec,
            surface: 0xfdf9f2,
            surface_alt: 0xfffdfa,
            border: 0xdcd7ce,
            text: 0x27231e,
            text_muted: 0x6e685f,
            accent: 0x7c5500,
            selection: 0xf6e5cc,
            playhead: 0x27231e,
            danger: 0x963d36,
            success: 0x316c40,
            accent_soft: 0xf6e5cc,
            on_accent: 0xffffff,
            warn: 0x7e5406,
            info: 0x1f6588,
            focus: 0x7c5500,
            series: [0x714e02, 0x04798e, 0x7e3c5a, 0x587736, 0x3e528c, 0x9a5838],
            key_white: 0xfffaf0,
            key_black: 0x2a2219,
            spacing_xs: 4.0,
            spacing_sm: 8.0,
            spacing_md: 12.0,
            spacing_lg: 18.0,
            space_2: 6.0,
            space_6: 24.0,
            space_7: 36.0,
            space_8: 48.0,
            radius: 4.0,
            radius_panel: 8.0,
            radius_overlay: 13.0,
            font_size: 13.0,
            font_size_sm: 11.0,
            font_size_2xs: 11.0,
            font_size_title: 15.5,
            font_size_l: 18.5,
            font_size_xl: 22.5,
            font_size_2xl: 27.0,
            motion: MotionTokens::DEFAULT,
        }
    }

    /// レトロテーマ（oxide-amber 系から別設計）。
    pub const fn retro() -> Self {
        Self {
            background: 0x14100a,
            surface: 0x1c1710,
            surface_alt: 0x241d14,
            border: 0x4a3a22,
            text: 0xf2ddb8,
            text_muted: 0xbda77f,
            accent: 0xf0b45c,
            selection: 0x3a2a12,
            playhead: 0xf2ddb8,
            danger: 0xf2988b,
            success: 0x9dc792,
            accent_soft: 0x3a2a12,
            on_accent: 0x1a1208,
            warn: 0xe6c07c,
            info: 0x8fb8cf,
            focus: 0xf0b45c,
            series: [0xeab765, 0x7fbfd0, 0xe2a0b8, 0xa7bd7b, 0xa9b6ec, 0xd39a7d],
            key_white: 0xf3dfb5,
            key_black: 0x1c160d,
            spacing_xs: 4.0,
            spacing_sm: 8.0,
            spacing_md: 12.0,
            spacing_lg: 18.0,
            space_2: 6.0,
            space_6: 24.0,
            space_7: 36.0,
            space_8: 48.0,
            radius: 4.0,
            radius_panel: 8.0,
            radius_overlay: 13.0,
            font_size: 13.0,
            font_size_sm: 11.0,
            font_size_2xs: 11.0,
            font_size_title: 15.5,
            font_size_l: 18.5,
            font_size_xl: 22.5,
            font_size_2xl: 27.0,
            motion: MotionTokens::DEFAULT,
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

    /// 色テーマが暗い背景か（キャンバスの紙面色の切替等）。
    pub fn is_dark(&self) -> bool {
        relative_luminance(self.background) < 0.5
    }

    /// series 1 始まり（1..=6）を引く。範囲外は 1 にフォールバック。
    pub fn series_color(&self, index: usize) -> u32 {
        let idx = index.saturating_sub(1).min(self.series.len() - 1);
        self.series[idx]
    }

    /// モーション値。
    pub fn motion_tokens(&self) -> MotionTokens {
        self.motion
    }
}

impl Default for ThemeTokens {
    fn default() -> Self {
        Self::dark()
    }
}

/// sRGB の相対輝度（WCAG 2.x）。
pub fn relative_luminance(color: u32) -> f64 {
    let channel = |shift: u32| -> f64 {
        let c = ((color >> shift) & 0xff) as f64 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let r = channel(16);
    let g = channel(8);
    let b = channel(0);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// 2 色のコントラスト比（1.0..=21.0）。
pub fn contrast_ratio(a: u32, b: u32) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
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

    #[test]
    fn dark_palette_matches_spec_hex() {
        let t = ThemeTokens::dark();
        assert_eq!(t.background, 0x120f0b);
        assert_eq!(t.surface, 0x16130f);
        assert_eq!(t.surface_alt, 0x1b1813);
        assert_eq!(t.border, 0x27231e);
        assert_eq!(t.text, 0xe6e0d9);
        assert_eq!(t.text_muted, 0xa49d94);
        assert_eq!(t.accent, 0xd1a255);
        assert_eq!(t.accent_soft, 0x2e220d);
        assert_eq!(t.on_accent, 0x000000);
        assert_eq!(t.danger, 0xed8c81);
        assert_eq!(t.warn, 0xd0a261);
        assert_eq!(t.success, 0x7fbc8c);
        assert_eq!(t.info, 0x71b4db);
        assert_eq!(t.playhead, t.text);
        assert_eq!(t.focus, t.accent);
        assert_eq!(
            t.series,
            [0xd7ac69, 0x44abc2, 0xe69aba, 0x86a866, 0x99b2f4, 0xce8767]
        );
        assert_eq!(t.key_white, 0xe8dccb);
        assert_eq!(t.key_black, 0x1c1711);
        assert_eq!(t.spacing_lg, 18.0);
        assert_eq!(t.radius, 4.0);
        assert_eq!(t.radius_panel, 8.0);
        assert_eq!(t.radius_overlay, 13.0);
        assert_eq!(t.font_size, 13.0);
        assert_eq!(t.font_size_sm, 11.0);
        assert_eq!(t.font_size_title, 15.5);
        assert_eq!(t.font_size_l, 18.5);
        assert_eq!(t.font_size_xl, 22.5);
        assert_eq!(t.font_size_2xl, 27.0);
        assert_eq!(
            [t.spacing_xs, t.spacing_sm, t.spacing_md, t.spacing_lg],
            [4.0, 8.0, 12.0, 18.0]
        );
        assert_eq!(
            [t.space_2, t.space_6, t.space_7, t.space_8],
            [6.0, 24.0, 36.0, 48.0]
        );
    }

    #[test]
    fn light_and_retro_palette_match_spec_hex() {
        let l = ThemeTokens::light();
        assert_eq!(l.background, 0xf7f3ec);
        assert_eq!(l.surface, 0xfdf9f2);
        assert_eq!(l.surface_alt, 0xfffdfa);
        assert_eq!(l.border, 0xdcd7ce);
        assert_eq!(l.text, 0x27231e);
        assert_eq!(l.text_muted, 0x6e685f);
        assert_eq!(l.accent, 0x7c5500);
        assert_eq!(l.accent_soft, 0xf6e5cc);
        assert_eq!(l.on_accent, 0xffffff);
        assert_eq!(l.danger, 0x963d36);
        assert_eq!(l.warn, 0x7e5406);
        assert_eq!(l.success, 0x316c40);
        assert_eq!(l.info, 0x1f6588);
        assert_eq!(
            l.series,
            [0x714e02, 0x04798e, 0x7e3c5a, 0x587736, 0x3e528c, 0x9a5838]
        );
        assert_eq!(l.key_white, 0xfffaf0);
        assert_eq!(l.key_black, 0x2a2219);

        let r = ThemeTokens::retro();
        assert_eq!(r.background, 0x14100a);
        assert_eq!(r.surface, 0x1c1710);
        assert_eq!(r.surface_alt, 0x241d14);
        assert_eq!(r.border, 0x4a3a22);
        assert_eq!(r.text, 0xf2ddb8);
        assert_eq!(r.text_muted, 0xbda77f);
        assert_eq!(r.accent, 0xf0b45c);
        assert_eq!(r.accent_soft, 0x3a2a12);
        assert_eq!(r.on_accent, 0x1a1208);
        assert_eq!(r.danger, 0xf2988b);
        assert_eq!(r.warn, 0xe6c07c);
        assert_eq!(r.success, 0x9dc792);
        assert_eq!(r.info, 0x8fb8cf);
        assert_eq!(
            r.series,
            [0xeab765, 0x7fbfd0, 0xe2a0b8, 0xa7bd7b, 0xa9b6ec, 0xd39a7d]
        );
        assert_eq!(r.key_white, 0xf3dfb5);
        assert_eq!(r.key_black, 0x1c160d);
    }

    #[test]
    fn motion_and_font_tokens_match_spec() {
        let m = ThemeTokens::dark().motion;
        assert_eq!(m.duration_micro, Duration::from_millis(120));
        assert_eq!(m.duration_small, Duration::from_millis(200));
        assert_eq!(m.duration_large, Duration::from_millis(300));
        assert_eq!(m.duration_xl, Duration::from_millis(450));
        assert_eq!(m.ease_out, [0.2, 0.8, 0.2, 1.0]);
        assert_eq!(m.ease_in, [0.4, 0.0, 1.0, 1.0]);
        assert_eq!(m.ease_inout, [0.65, 0.0, 0.35, 1.0]);
        assert_eq!(FONT_UI, "IBM Plex Sans JP");
        assert_eq!(FONT_DISPLAY, "Barlow Condensed");
        assert_eq!(FONT_MONO, "JetBrains Mono");
        assert_eq!(FONT_FALLBACK_UI, "Noto Sans CJK JP");
    }

    #[test]
    fn major_pairs_meet_contrast_4_5() {
        // §5.1 の主要ペア（実測: dark 14.59/6.90/7.94/9.01/7.64/8.35 等）。
        for (name, t) in [
            ("dark", ThemeTokens::dark()),
            ("light", ThemeTokens::light()),
            ("retro", ThemeTokens::retro()),
        ] {
            let pairs = [
                ("text/bg", t.text, t.background),
                ("text/surface", t.text, t.surface),
                ("muted/surface", t.text_muted, t.surface),
                ("accent/surface", t.accent, t.surface),
                ("on_accent/accent", t.on_accent, t.accent),
                ("danger/surface", t.danger, t.surface),
                ("ok/surface", t.success, t.surface),
                ("info/surface", t.info, t.surface),
            ];
            for (pair, fg, bg) in pairs {
                let ratio = contrast_ratio(fg, bg);
                assert!(ratio >= 4.5, "{name} {pair} contrast {ratio:.2} < 4.5");
            }
        }
    }

    #[test]
    fn spec_measured_contrast_values_are_close() {
        let d = ThemeTokens::dark();
        let l = ThemeTokens::light();
        let r = ThemeTokens::retro();
        let close = |actual: f64, expected: f64| (actual - expected).abs() < 0.15;
        assert!(close(contrast_ratio(d.text, d.background), 14.59));
        assert!(close(contrast_ratio(d.text_muted, d.surface), 6.90));
        assert!(close(contrast_ratio(d.accent, d.surface), 7.94));
        assert!(close(contrast_ratio(d.on_accent, d.accent), 9.01));
        assert!(close(contrast_ratio(l.text, l.background), 14.11));
        assert!(close(contrast_ratio(l.text_muted, l.surface), 5.25));
        assert!(close(contrast_ratio(l.accent, l.surface), 6.34));
        assert!(close(contrast_ratio(l.on_accent, l.accent), 6.65));
        assert!(close(contrast_ratio(r.text, r.surface), 13.41));
        assert!(close(contrast_ratio(r.text_muted, r.surface), 7.63));
        assert!(close(contrast_ratio(r.accent, r.surface), 9.66));
        assert!(close(contrast_ratio(r.on_accent, r.accent), 10.04));
    }

    #[test]
    fn dark_detection_and_series_lookup() {
        assert!(ThemeTokens::dark().is_dark());
        assert!(ThemeTokens::retro().is_dark());
        assert!(!ThemeTokens::light().is_dark());
        let t = ThemeTokens::dark();
        assert_eq!(t.series_color(1), t.series[0]);
        assert_eq!(t.series_color(6), t.series[5]);
        assert_eq!(t.series_color(0), t.series[0]);
        assert_eq!(t.series_color(99), t.series[5]);
    }
}
