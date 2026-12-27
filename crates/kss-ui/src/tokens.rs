//! テーマトークン（純データ）。
//!
//! 色は `0xRRGGBB` の整数、寸法は論理ピクセル（f32）で持つ。
//! GPUI への変換は `primitives` 側で行うため、このモジュールは
//! ウィンドウなしで単体テストできる。コンテナ契約は
//! [`kss_container_api::ThemeRef`]（キー）だけを参照し、
//! 実値はここが所有する。
//!
//! T32（Refined Console v2 / A Quiet Console）で `glacial-ink`（dark/light）と
//! `warm-tape`（retro）へ刷新した。既存フィールド名は互換を保ち、
//! `space_9` 等の追加トークンを定義している。

use std::time::Duration;

use kss_container_api::ThemeRef;

/// UI 書体（同梱、OFL）。Latin は Instrument Sans、和文は
/// `FONT_JP`（IBM Plex Sans JP）へフォールバックする。
pub const FONT_UI: &str = "Instrument Sans";
/// 表示・タイムコード書体。v2 では UI と同じ Instrument Sans（500）を使う。
/// 旧 `FONT_DISPLAY` 参照との互換用エイリアス。
pub const FONT_DISPLAY: &str = "Instrument Sans";
/// 和文 UI 書体（同梱、OFL）。Instrument Sans の日本語フォールバック。
pub const FONT_JP: &str = "IBM Plex Sans JP";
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

/// A Quiet Console の主要寸法（論理 px）。
pub mod dimensions {
    /// トップバー高（v2: 60px 統合トランスポート）。
    pub const TOPBAR_HEIGHT: f32 = 60.0;
    /// インスペクタ幅（288px）。
    pub const INSPECTOR_WIDTH: f32 = 288.0;
    /// 中央領域の最小幅。
    pub const CENTER_MIN_WIDTH: f32 = 520.0;
    /// 下部トレイ高（164px）。
    pub const BOTTOM_TRAY_HEIGHT: f32 = 164.0;
    /// フッター高（28px）。
    pub const FOOTER_HEIGHT: f32 = 28.0;
    /// パネル見出し高（44px）。
    pub const PANEL_HEADER_HEIGHT: f32 = 44.0;
    /// コンパクトなパネル見出し高（40px、下部トレイ / ミキサー等）。
    pub const PANEL_HEADER_COMPACT_HEIGHT: f32 = 40.0;
    /// ツールバー高（40px）。
    pub const TOOLBAR_HEIGHT: f32 = 40.0;
    /// タイムライン左のトラック列幅（172px）。C 案では 160px に圧縮する。
    pub const TIMELINE_TRACK_HEADER_WIDTH: f32 = 172.0;
    /// タイムライン左列のコンパクト幅（C 案 / 狭幅用）。
    pub const TIMELINE_TRACK_HEADER_COMPACT_WIDTH: f32 = 160.0;
    /// タイムラインのルーラー高。
    pub const TIMELINE_RULER_HEIGHT: f32 = 24.0;
    /// 通常ボタン高（32px）。
    pub const BUTTON_HEIGHT: f32 = 32.0;
    /// ツールバーボタン高（28px）。
    pub const TOOLBAR_BUTTON_HEIGHT: f32 = 28.0;
    /// アイコンボタンの一辺（32px）。
    pub const ICON_BUTTON_SIZE: f32 = 32.0;
    /// 再生ボタンの直径（40px）。
    pub const PLAY_BUTTON_HEIGHT: f32 = 40.0;
    /// 補助トグル高（M/S 等、24px）。
    pub const TOGGLE_HEIGHT: f32 = 24.0;
    /// M/S トグルの実寸（24×22）。
    pub const MS_TOGGLE_WIDTH: f32 = 24.0;
    /// M/S トグルの実寸（高さ 22）。
    pub const MS_TOGGLE_HEIGHT: f32 = 22.0;
    /// フィールド高（32px）。
    pub const FIELD_HEIGHT: f32 = 32.0;
    /// Score パートレール幅。
    pub const SCORE_PART_RAIL_WIDTH: f32 = 196.0;
    /// Score 音符パレット高。
    pub const NOTE_PALETTE_HEIGHT: f32 = 58.0;
    /// バナー高（v2: 44px）。
    pub const BANNER_HEIGHT: f32 = 44.0;
    /// 画面鍵盤の白鍵高。
    pub const KEY_WHITE_HEIGHT: f32 = 104.0;
    /// 画面鍵盤の黒鍵高。
    pub const KEY_BLACK_HEIGHT: f32 = 64.0;
    /// フォーカスリングの太さ（accent 2px）。
    pub const FOCUS_RING_WIDTH: f32 = 2.0;
    /// フォーカスリングのオフセット（2px。横 fader 容器のみ 3px）。
    pub const FOCUS_RING_OFFSET: f32 = 2.0;
    /// 横向き fader 容器のフォーカスリングオフセット。
    pub const FOCUS_RING_OFFSET_FADER: f32 = 3.0;
}

/// 標高・影のトークン。影はオーバーレイだけに使い、グローは使わない。
pub mod elevation {
    /// オーバーレイの影の縦オフセット（8px）。
    pub const OVERLAY_OFFSET_Y: f32 = 8.0;
    /// オーバーレイの影のぼかし（24px）。
    pub const OVERLAY_BLUR: f32 = 24.0;
    /// オーバーレイの影の不透明度。
    pub const OVERLAY_ALPHA: f32 = 0.28;
}

/// モーショントークン（Refined Console v2）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionTokens {
    /// micro 遷移（hover / press / banner退場 / theme切替）。
    pub duration_micro: Duration,
    /// small 遷移（タブ / オーバーレイ / バナー入場）。
    pub duration_small: Duration,
    /// large 遷移（パネル / シート開）。
    pub duration_large: Duration,
    /// xl 遷移（初回レイアウト予約）。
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
    /// 再生位置（`--playhead` = accent。単一信号色）。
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
    /// series 1..6（予備。timeline / mixer / waveform では使わない）。
    pub series: [u32; 6],
    /// 画面鍵盤の白鍵。
    pub key_white: u32,
    /// 画面鍵盤の黒鍵。
    pub key_black: u32,
    /// 余白（極小、`--sp-1` = 4px）。
    pub spacing_xs: f32,
    /// 余白（小、`--sp-2` = 8px）。
    pub spacing_sm: f32,
    /// 余白（中、`--sp-3` = 12px）。
    pub spacing_md: f32,
    /// 余白（大、`--sp-4` = 16px）。
    pub spacing_lg: f32,
    /// 追加余白 `--sp-2`（8px、`spacing_sm` の別名互換）。
    pub space_2: f32,
    /// 追加余白 `--sp-6`（24px）。
    pub space_6: f32,
    /// 追加余白 `--sp-7`（32px）。
    pub space_7: f32,
    /// 追加余白 `--sp-8`（48px）。
    pub space_8: f32,
    /// 追加余白 `--sp-9`（64px）。
    pub space_9: f32,
    /// 角丸（コントロール、`--radius-s` = 4px）。
    pub radius: f32,
    /// パネル・セグメント容器用角丸（`--radius-m` = 8px）。
    pub radius_panel: f32,
    /// オーバーレイ・モーダル用角丸（`--radius-l` = 14px）。
    pub radius_overlay: f32,
    /// 丸ボタン・メーター用角丸（`--radius-pill` = 999px）。
    pub radius_pill: f32,
    /// 本文フォントサイズ（`--fs-s` = 14px）。
    pub font_size: f32,
    /// 小フォントサイズ（`--fs-xs` = 11px）。
    pub font_size_sm: f32,
    /// 極小ラベルサイズ（`--fs-2xs` = 11px）。
    pub font_size_2xs: f32,
    /// 見出しフォントサイズ（`--fs-m` = 17.5px）。
    pub font_size_title: f32,
    /// `--fs-l`（22px）。
    pub font_size_l: f32,
    /// `--fs-xl`（27.5px）。
    pub font_size_xl: f32,
    /// `--fs-2xl`（34px、タイムコード）。
    pub font_size_2xl: f32,
    /// モーショントークン。
    pub motion: MotionTokens,
}

impl ThemeTokens {
    /// ダークテーマ（既定、glacial-ink）。
    pub const fn dark() -> Self {
        Self {
            background: 0x0d1011,
            surface: 0x111415,
            surface_alt: 0x151819,
            border: 0x1e2325,
            text: 0xd9dfe2,
            text_muted: 0x98a0a3,
            accent: 0x5eb8db,
            selection: 0x0f2731,
            playhead: 0x5eb8db,
            danger: 0xe88f85,
            success: 0x84ba8f,
            accent_soft: 0x0f2731,
            on_accent: 0x000000,
            warn: 0xcca369,
            info: 0x6bbbb6,
            focus: 0x5eb8db,
            series: [0x72c0e0, 0xca8495, 0x95c38d, 0x8f96d2, 0xe1a67c, 0x4eadab],
            key_white: 0xe6eaec,
            key_black: 0x14191b,
            spacing_xs: 4.0,
            spacing_sm: 8.0,
            spacing_md: 12.0,
            spacing_lg: 16.0,
            space_2: 8.0,
            space_6: 24.0,
            space_7: 32.0,
            space_8: 48.0,
            space_9: 64.0,
            radius: 4.0,
            radius_panel: 8.0,
            radius_overlay: 14.0,
            radius_pill: 999.0,
            font_size: 14.0,
            font_size_sm: 11.0,
            font_size_2xs: 11.0,
            font_size_title: 17.5,
            font_size_l: 22.0,
            font_size_xl: 27.5,
            font_size_2xl: 34.0,
            motion: MotionTokens::DEFAULT,
        }
    }

    /// ライトテーマ（glacial-ink light）。
    pub const fn light() -> Self {
        Self {
            background: 0xeff4f6,
            surface: 0xf5fafd,
            surface_alt: 0xfcfefe,
            border: 0xd2d9db,
            text: 0x1c2022,
            text_muted: 0x636a6d,
            accent: 0x036785,
            selection: 0xd1edfa,
            playhead: 0x036785,
            danger: 0x91423b,
            success: 0x376b44,
            accent_soft: 0xd1edfa,
            on_accent: 0xffffff,
            warn: 0x7b5519,
            info: 0x0f6c67,
            focus: 0x036785,
            series: [0x035e79, 0x965566, 0x376131, 0x60669f, 0x7a471e, 0x087c7a],
            key_white: 0xfcfdfe,
            key_black: 0x1f2426,
            spacing_xs: 4.0,
            spacing_sm: 8.0,
            spacing_md: 12.0,
            spacing_lg: 16.0,
            space_2: 8.0,
            space_6: 24.0,
            space_7: 32.0,
            space_8: 48.0,
            space_9: 64.0,
            radius: 4.0,
            radius_panel: 8.0,
            radius_overlay: 14.0,
            radius_pill: 999.0,
            font_size: 14.0,
            font_size_sm: 11.0,
            font_size_2xs: 11.0,
            font_size_title: 17.5,
            font_size_l: 22.0,
            font_size_xl: 27.5,
            font_size_2xl: 34.0,
            motion: MotionTokens::DEFAULT,
        }
    }

    /// レトロテーマ（warm-tape 生成のダーク）。
    pub const fn retro() -> Self {
        Self {
            background: 0x120f0b,
            surface: 0x17130f,
            surface_alt: 0x1c1714,
            border: 0x28231e,
            text: 0xe7e0d9,
            text_muted: 0xa69d94,
            accent: 0xd69e64,
            selection: 0x302111,
            playhead: 0xd69e64,
            danger: 0xe88f85,
            success: 0x84ba8f,
            accent_soft: 0x302111,
            on_accent: 0x000000,
            warn: 0xcca369,
            info: 0x78b3d6,
            focus: 0xd69e64,
            series: [0xdca976, 0x4cacb4, 0xdc9ec5, 0x96a362, 0x8eb7ed, 0xcd8777],
            key_white: 0xe6dfd6,
            key_black: 0x221a12,
            spacing_xs: 4.0,
            spacing_sm: 8.0,
            spacing_md: 12.0,
            spacing_lg: 16.0,
            space_2: 8.0,
            space_6: 24.0,
            space_7: 32.0,
            space_8: 48.0,
            space_9: 64.0,
            radius: 4.0,
            radius_panel: 8.0,
            radius_overlay: 14.0,
            radius_pill: 999.0,
            font_size: 14.0,
            font_size_sm: 11.0,
            font_size_2xs: 11.0,
            font_size_title: 17.5,
            font_size_l: 22.0,
            font_size_xl: 27.5,
            font_size_2xl: 34.0,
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
    /// v2 のクロームでは使わず、データ可視化用の予備トークン。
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
        assert!(t.spacing_lg < t.space_6);
        assert!(t.space_6 < t.space_7 && t.space_7 < t.space_8 && t.space_8 < t.space_9);
        assert!(t.radius > 0.0 && t.font_size_sm < t.font_size);
        assert!(t.font_size < t.font_size_title);
    }

    #[test]
    fn dark_palette_matches_spec_hex() {
        let t = ThemeTokens::dark();
        assert_eq!(t.background, 0x0d1011);
        assert_eq!(t.surface, 0x111415);
        assert_eq!(t.surface_alt, 0x151819);
        assert_eq!(t.border, 0x1e2325);
        assert_eq!(t.text, 0xd9dfe2);
        assert_eq!(t.text_muted, 0x98a0a3);
        assert_eq!(t.accent, 0x5eb8db);
        assert_eq!(t.accent_soft, 0x0f2731);
        assert_eq!(t.selection, 0x0f2731);
        assert_eq!(t.on_accent, 0x000000);
        assert_eq!(t.danger, 0xe88f85);
        assert_eq!(t.warn, 0xcca369);
        assert_eq!(t.success, 0x84ba8f);
        assert_eq!(t.info, 0x6bbbb6);
        assert_eq!(t.playhead, t.accent);
        assert_eq!(t.focus, t.accent);
        assert_eq!(
            t.series,
            [0x72c0e0, 0xca8495, 0x95c38d, 0x8f96d2, 0xe1a67c, 0x4eadab]
        );
        assert_eq!(t.key_white, 0xe6eaec);
        assert_eq!(t.key_black, 0x14191b);
        assert_eq!(t.spacing_lg, 16.0);
        assert_eq!(t.radius, 4.0);
        assert_eq!(t.radius_panel, 8.0);
        assert_eq!(t.radius_overlay, 14.0);
        assert_eq!(t.radius_pill, 999.0);
        assert_eq!(t.font_size, 14.0);
        assert_eq!(t.font_size_sm, 11.0);
        assert_eq!(t.font_size_title, 17.5);
        assert_eq!(t.font_size_l, 22.0);
        assert_eq!(t.font_size_xl, 27.5);
        assert_eq!(t.font_size_2xl, 34.0);
        assert_eq!(
            [t.spacing_xs, t.spacing_sm, t.spacing_md, t.spacing_lg],
            [4.0, 8.0, 12.0, 16.0]
        );
        assert_eq!(
            [t.space_2, t.space_6, t.space_7, t.space_8, t.space_9],
            [8.0, 24.0, 32.0, 48.0, 64.0]
        );
    }

    #[test]
    fn light_and_retro_palette_match_spec_hex() {
        let l = ThemeTokens::light();
        assert_eq!(l.background, 0xeff4f6);
        assert_eq!(l.surface, 0xf5fafd);
        assert_eq!(l.surface_alt, 0xfcfefe);
        assert_eq!(l.border, 0xd2d9db);
        assert_eq!(l.text, 0x1c2022);
        assert_eq!(l.text_muted, 0x636a6d);
        assert_eq!(l.accent, 0x036785);
        assert_eq!(l.accent_soft, 0xd1edfa);
        assert_eq!(l.selection, 0xd1edfa);
        assert_eq!(l.on_accent, 0xffffff);
        assert_eq!(l.danger, 0x91423b);
        assert_eq!(l.warn, 0x7b5519);
        assert_eq!(l.success, 0x376b44);
        assert_eq!(l.info, 0x0f6c67);
        assert_eq!(
            l.series,
            [0x035e79, 0x965566, 0x376131, 0x60669f, 0x7a471e, 0x087c7a]
        );
        assert_eq!(l.key_white, 0xfcfdfe);
        assert_eq!(l.key_black, 0x1f2426);

        let r = ThemeTokens::retro();
        assert_eq!(r.background, 0x120f0b);
        assert_eq!(r.surface, 0x17130f);
        assert_eq!(r.surface_alt, 0x1c1714);
        assert_eq!(r.border, 0x28231e);
        assert_eq!(r.text, 0xe7e0d9);
        assert_eq!(r.text_muted, 0xa69d94);
        assert_eq!(r.accent, 0xd69e64);
        assert_eq!(r.accent_soft, 0x302111);
        assert_eq!(r.selection, 0x302111);
        assert_eq!(r.on_accent, 0x000000);
        assert_eq!(r.danger, 0xe88f85);
        assert_eq!(r.warn, 0xcca369);
        assert_eq!(r.success, 0x84ba8f);
        assert_eq!(r.info, 0x78b3d6);
        assert_eq!(
            r.series,
            [0xdca976, 0x4cacb4, 0xdc9ec5, 0x96a362, 0x8eb7ed, 0xcd8777]
        );
        assert_eq!(r.key_white, 0xe6dfd6);
        assert_eq!(r.key_black, 0x221a12);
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
        assert_eq!(FONT_UI, "Instrument Sans");
        assert_eq!(FONT_DISPLAY, "Instrument Sans");
        assert_eq!(FONT_JP, "IBM Plex Sans JP");
        assert_eq!(FONT_MONO, "JetBrains Mono");
        assert_eq!(FONT_FALLBACK_UI, "Noto Sans CJK JP");
    }

    #[test]
    fn dimensions_match_quiet_console_spec() {
        assert_eq!(dimensions::TOPBAR_HEIGHT, 60.0);
        assert_eq!(dimensions::INSPECTOR_WIDTH, 288.0);
        assert_eq!(dimensions::CENTER_MIN_WIDTH, 520.0);
        assert_eq!(dimensions::BOTTOM_TRAY_HEIGHT, 164.0);
        assert_eq!(dimensions::FOOTER_HEIGHT, 28.0);
        assert_eq!(dimensions::PANEL_HEADER_HEIGHT, 44.0);
        assert_eq!(dimensions::PANEL_HEADER_COMPACT_HEIGHT, 40.0);
        assert_eq!(dimensions::TOOLBAR_HEIGHT, 40.0);
        assert_eq!(dimensions::TIMELINE_TRACK_HEADER_WIDTH, 172.0);
        assert_eq!(dimensions::TIMELINE_TRACK_HEADER_COMPACT_WIDTH, 160.0);
        assert_eq!(dimensions::TIMELINE_RULER_HEIGHT, 24.0);
        assert_eq!(dimensions::BUTTON_HEIGHT, 32.0);
        assert_eq!(dimensions::TOOLBAR_BUTTON_HEIGHT, 28.0);
        assert_eq!(dimensions::ICON_BUTTON_SIZE, 32.0);
        assert_eq!(dimensions::PLAY_BUTTON_HEIGHT, 40.0);
        assert_eq!(dimensions::BANNER_HEIGHT, 44.0);
        assert_eq!(dimensions::FOCUS_RING_WIDTH, 2.0);
        assert_eq!(dimensions::FOCUS_RING_OFFSET, 2.0);
        assert_eq!(elevation::OVERLAY_OFFSET_Y, 8.0);
        assert_eq!(elevation::OVERLAY_BLUR, 24.0);
    }

    #[test]
    fn major_pairs_meet_contrast_4_5() {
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
        assert!(close(contrast_ratio(d.text, d.background), 14.19));
        assert!(close(contrast_ratio(d.text_muted, d.surface), 6.96));
        assert!(close(contrast_ratio(d.accent, d.surface), 8.24));
        assert!(close(contrast_ratio(d.on_accent, d.accent), 9.36));
        assert!(close(contrast_ratio(l.text, l.background), 14.81));
        assert!(close(contrast_ratio(l.text_muted, l.surface), 5.24));
        assert!(close(contrast_ratio(l.accent, l.surface), 6.09));
        assert!(close(contrast_ratio(l.on_accent, l.accent), 6.40));
        assert!(close(contrast_ratio(r.text, r.background), 14.62));
        assert!(close(contrast_ratio(r.text_muted, r.surface), 6.93));
        assert!(close(contrast_ratio(r.accent, r.surface), 7.86));
        assert!(close(contrast_ratio(r.on_accent, r.accent), 8.93));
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
