//! 最小プリミティブ（GPUI 要素）。
//!
//! トークンだけを入力として取り、色・余白・角丸・書体・フォーカスを一貫させる。
//! 高度な部品（DockArea 等）は `gpui-component` をシェル側で使い、
//! ここでは Refined Console v2（A Quiet Console）の状態（hover / selected /
//! focus / disabled）と、空・バナー・エラーカード・progress・fader・鍵盤の
//! 最小 API を提供する。

use gpui::{
    Animation, AnimationExt, App, BoxShadow, ClickEvent, Div, FontWeight, InteractiveElement,
    IntoElement, ParentElement, PathBuilder, SharedString, StatefulInteractiveElement, Styled,
    Window, canvas, div, point, px, relative, rgb, transparent_black,
};

use crate::fonts::{display_font, mono_font, ui_font, ui_font_weight};
use crate::tokens::{ThemeTokens, dimensions};

/// テキストの役割。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKind {
    /// 本文（UI 14 / 400）。
    Body,
    /// 補助・ラベル（UI 11 / 400・muted）。
    Muted,
    /// 見出し（UI 17.5 / 600）。
    Title,
    /// 数値・コード（Mono 11・muted）。
    Mono,
    /// 表示・タイムコード（Instrument Sans 500 / 34）。
    Display,
}

/// ラベル要素を作る（トークンのみ参照）。
pub fn text_label(text: impl Into<SharedString>, tokens: &ThemeTokens, kind: TextKind) -> Div {
    let styled = match kind {
        TextKind::Body => div()
            .font(ui_font())
            .text_size(px(tokens.font_size))
            .text_color(rgb(tokens.text)),
        TextKind::Muted => div()
            .font(ui_font())
            .text_size(px(tokens.font_size_sm))
            .text_color(rgb(tokens.text_muted)),
        TextKind::Title => div()
            .font(ui_font_weight(600.0))
            .text_size(px(tokens.font_size_title))
            .text_color(rgb(tokens.text)),
        TextKind::Mono => div()
            .font(mono_font())
            .text_size(px(tokens.font_size_sm))
            .text_color(rgb(tokens.text_muted)),
        TextKind::Display => div()
            .font(display_font())
            .text_size(px(tokens.font_size_2xl))
            .text_color(rgb(tokens.text)),
    };
    styled.child(text.into())
}

/// ボタンの視覚種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonVariant {
    /// 通常ボタン（未選択は raised、選択は accent-soft + accent 枠）。
    Normal,
    /// プライマリ／再生アクティブ（選択時 accent 面 + on-accent）。
    Primary,
}

/// ボタンの状態別色セット（単体テスト用にも公開）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ButtonColors {
    pub bg: u32,
    pub border: u32,
    pub fg: u32,
    pub hover_bg: u32,
    pub hover_border: u32,
    pub active_bg: u32,
    pub active_border: u32,
}

/// A Quiet Console §4.2 のボタン状態を計算する。
pub fn button_colors(
    tokens: &ThemeTokens,
    selected: bool,
    variant: ButtonVariant,
    disabled: bool,
) -> ButtonColors {
    if disabled {
        // 破線枠＋muted 文字＋背景なし相当（面は親の surface に溶かす）。
        return ButtonColors {
            bg: tokens.surface,
            border: tokens.border,
            fg: tokens.text_muted,
            hover_bg: tokens.surface,
            hover_border: tokens.border,
            active_bg: tokens.surface,
            active_border: tokens.border,
        };
    }
    match (variant, selected) {
        (ButtonVariant::Primary, true) => ButtonColors {
            bg: tokens.accent,
            border: tokens.accent,
            fg: tokens.on_accent,
            hover_bg: tokens.accent,
            hover_border: tokens.accent,
            active_bg: tokens.accent,
            active_border: tokens.accent,
        },
        (ButtonVariant::Normal, true) | (ButtonVariant::Primary, false) => {
            if variant == ButtonVariant::Primary && !selected {
                ButtonColors {
                    bg: tokens.surface_alt,
                    border: tokens.border,
                    fg: tokens.text,
                    hover_bg: tokens.surface,
                    hover_border: tokens.text_muted,
                    active_bg: tokens.accent_soft,
                    active_border: tokens.accent,
                }
            } else {
                ButtonColors {
                    bg: tokens.accent_soft,
                    border: tokens.accent,
                    fg: tokens.accent,
                    hover_bg: tokens.accent_soft,
                    hover_border: tokens.accent,
                    active_bg: tokens.accent_soft,
                    active_border: tokens.accent,
                }
            }
        }
        _ => ButtonColors {
            bg: tokens.surface_alt,
            border: tokens.border,
            fg: tokens.text,
            hover_bg: tokens.surface,
            hover_border: tokens.text_muted,
            active_bg: tokens.accent_soft,
            active_border: tokens.accent,
        },
    }
}

fn button_height(compact: bool) -> f32 {
    if compact {
        dimensions::TOOLBAR_BUTTON_HEIGHT
    } else {
        dimensions::BUTTON_HEIGHT
    }
}

#[allow(clippy::too_many_arguments)]
fn build_tool_button<E: Into<gpui::ElementId>>(
    id: E,
    label: impl Into<SharedString>,
    tokens: &ThemeTokens,
    selected: bool,
    disabled: bool,
    variant: ButtonVariant,
    compact: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
    let t = *tokens;
    let label: SharedString = label.into();
    let aria = label.clone();
    let colors = button_colors(&t, selected, variant, disabled);
    // ツールバーの小型ボタンは静かなクローム（非選択は透明、hover で面が出る）。
    let quiet = compact && variant == ButtonVariant::Normal && !selected;
    let bg: gpui::Hsla = if disabled || quiet {
        transparent_black()
    } else {
        rgb(colors.bg).into()
    };
    let border: gpui::Hsla = if disabled {
        rgb(mix_color(t.text_muted, colors.border, 0.45)).into()
    } else if quiet {
        transparent_black()
    } else {
        rgb(colors.border).into()
    };
    let fg = if quiet && !selected {
        t.text_muted
    } else {
        colors.fg
    };
    let hover_bg = if quiet {
        t.surface_alt
    } else {
        colors.hover_bg
    };
    let hover_border = if quiet { t.border } else { colors.hover_border };
    let active_bg = colors.active_bg;
    let active_border = colors.active_border;
    let focus_color = t.accent;
    let radius = t.radius;
    let font_size = if compact { t.font_size_sm } else { t.font_size };
    let height = button_height(compact);
    let pad_x = if compact {
        t.spacing_sm
    } else {
        t.spacing_md - t.spacing_xs
    };
    let mut button = div()
        .id(id)
        .aria_label(aria)
        .aria_selected(selected)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(height))
        .px(px(pad_x))
        .rounded(px(radius))
        .bg(bg)
        .border_1()
        .border_color(border)
        .font(ui_font())
        .font_weight(FontWeight(if selected { 600.0 } else { 500.0 }))
        .text_size(px(font_size))
        .text_color(rgb(fg))
        .focusable()
        .focus_visible(move |style| {
            style.border_2().border_color(rgb(focus_color)).shadow(vec![
                BoxShadow::new(px(0.0), px(0.0), rgb(focus_color).into())
                    .spread_radius(px(2.0))
                    .blur_radius(px(2.0)),
            ])
        });
    if disabled {
        button = button.border_dashed().child(label);
    } else {
        button = button
            .cursor_pointer()
            .hover(move |style| style.bg(rgb(hover_bg)).border_color(rgb(hover_border)))
            .active(move |style| style.bg(rgb(active_bg)).border_color(rgb(active_border)))
            .on_click(on_click)
            .child(label);
    }
    button
}

/// アイコンの図形種別（絵文字を使わず Canvas で描く）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconKind {
    Play,
    Stop,
    Undo,
    Redo,
    Theme,
    Close,
    Folder,
    Save,
}

/// 16×16 の図形アイコンを Canvas で描く。
pub fn icon_canvas(kind: IconKind, color: u32) -> gpui::Canvas<()> {
    let c = rgb(color);
    canvas(
        move |_bounds, _window, _cx| (),
        move |bounds, (), window, _cx| {
            let l = bounds.left();
            let t = bounds.top();
            let w = bounds.size.width;
            let h = bounds.size.height;
            let p = |fx: f32, fy: f32| point(l + w * fx, t + h * fy);
            match kind {
                IconKind::Play => {
                    let mut b = PathBuilder::fill();
                    b.move_to(p(0.28, 0.16));
                    b.line_to(p(0.82, 0.50));
                    b.line_to(p(0.28, 0.84));
                    b.close();
                    if let Ok(path) = b.build() {
                        window.paint_path(path, c);
                    }
                }
                IconKind::Stop => {
                    let x = l + w * 0.24;
                    let y = t + h * 0.24;
                    window.paint_quad(gpui::fill(
                        gpui::Bounds {
                            origin: point(x, y),
                            size: gpui::size(w * 0.52, h * 0.52),
                        },
                        c,
                    ));
                }
                IconKind::Undo | IconKind::Redo => {
                    let mirror = kind == IconKind::Redo;
                    let mx = |fx: f32| if mirror { 1.0 - fx } else { fx };
                    let mut b = PathBuilder::stroke(px(1.5));
                    b.move_to(p(mx(0.18), 0.44));
                    b.line_to(p(mx(0.62), 0.44));
                    b.curve_to(p(mx(0.86), 0.56), p(mx(0.82), 0.44));
                    b.line_to(p(mx(0.78), 0.76));
                    b.line_to(p(mx(0.42), 0.76));
                    b.move_to(p(mx(0.18), 0.44));
                    b.line_to(p(mx(0.34), 0.26));
                    b.move_to(p(mx(0.18), 0.44));
                    b.line_to(p(mx(0.34), 0.62));
                    if let Ok(path) = b.build() {
                        window.paint_path(path, c);
                    }
                }
                IconKind::Theme => {
                    let x = l + w * 0.18;
                    let y = t + h * 0.18;
                    let s = w * 0.64;
                    window.paint_quad(gpui::outline(
                        gpui::Bounds {
                            origin: point(x, y),
                            size: gpui::size(s, s),
                        },
                        c,
                        gpui::BorderStyle::Solid,
                    ));
                    window.paint_quad(gpui::fill(
                        gpui::Bounds {
                            origin: point(x, y),
                            size: gpui::size(s * 0.5, s),
                        },
                        c,
                    ));
                }
                IconKind::Close => {
                    let mut b = PathBuilder::stroke(px(1.6));
                    b.move_to(p(0.24, 0.24));
                    b.line_to(p(0.76, 0.76));
                    b.move_to(p(0.76, 0.24));
                    b.line_to(p(0.24, 0.76));
                    if let Ok(path) = b.build() {
                        window.paint_path(path, c);
                    }
                }
                IconKind::Folder => {
                    let x = l + w * 0.14;
                    let y = t + h * 0.26;
                    window.paint_quad(gpui::fill(
                        gpui::Bounds {
                            origin: point(x, y),
                            size: gpui::size(w * 0.72, h * 0.5),
                        },
                        c,
                    ));
                }
                IconKind::Save => {
                    let x = l + w * 0.2;
                    let y = t + h * 0.16;
                    window.paint_quad(gpui::outline(
                        gpui::Bounds {
                            origin: point(x, y),
                            size: gpui::size(w * 0.6, h * 0.68),
                        },
                        c,
                        gpui::BorderStyle::Solid,
                    ));
                    window.paint_quad(gpui::fill(
                        gpui::Bounds {
                            origin: point(x + w * 0.12, y + h * 0.42),
                            size: gpui::size(w * 0.36, h * 0.34),
                        },
                        c,
                    ));
                }
            }
        },
    )
    .size(px(16.0))
}

#[allow(clippy::too_many_arguments)]
fn build_icon_button(
    id: &'static str,
    icon: IconKind,
    aria_label: impl Into<SharedString>,
    tokens: &ThemeTokens,
    selected: bool,
    variant: ButtonVariant,
    compact: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
    let t = *tokens;
    let primary = variant == ButtonVariant::Primary;
    let size = if primary {
        dimensions::PLAY_BUTTON_HEIGHT
    } else {
        button_height(compact)
    };
    let radius = if primary { t.radius_pill } else { t.radius };
    let (bg, border, fg, hover_bg, hover_border) = if primary {
        if selected {
            (
                rgb(t.accent).into(),
                rgb(t.accent).into(),
                t.on_accent,
                t.accent,
                t.accent,
            )
        } else {
            (
                rgb(t.surface_alt).into(),
                rgb(t.border).into(),
                t.text,
                t.surface,
                t.text_muted,
            )
        }
    } else if selected {
        (
            rgb(t.accent_soft).into(),
            rgb(t.accent).into(),
            t.accent,
            t.accent_soft,
            t.accent,
        )
    } else {
        (
            transparent_black(),
            transparent_black(),
            t.text_muted,
            t.surface_alt,
            t.border,
        )
    };
    let active_bg = t.accent_soft;
    let active_border = t.accent;
    let focus_color = t.focus;
    let mut button = div()
        .id(id)
        .aria_label(aria_label)
        .aria_selected(selected)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(px(radius))
        .bg(bg)
        .border_1()
        .border_color(border)
        .cursor_pointer()
        .focusable()
        .focus_visible(move |style| {
            style.border_2().border_color(rgb(focus_color)).shadow(vec![
                BoxShadow::new(px(0.0), px(0.0), rgb(focus_color).into())
                    .spread_radius(px(2.0))
                    .blur_radius(px(2.0)),
            ])
        })
        .hover(move |style| style.bg(rgb(hover_bg)).border_color(rgb(hover_border)))
        .on_click(on_click);
    if !(primary && selected) {
        button =
            button.active(move |style| style.bg(rgb(active_bg)).border_color(rgb(active_border)));
    }
    button.child(icon_canvas(icon, fg))
}

/// 図形アイコンのみのアイコンボタン（32px、aria-label 必須、非選択は quiet）。
pub fn icon_tool_button(
    id: &'static str,
    icon: IconKind,
    aria_label: impl Into<SharedString>,
    tokens: &ThemeTokens,
    selected: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
    build_icon_button(
        id,
        icon,
        aria_label,
        tokens,
        selected,
        ButtonVariant::Normal,
        false,
        on_click,
    )
}

/// 動的 ID（タプルなど）を受け取れる小型ツールバーボタン（一覧行用）。
pub fn compact_tool_button_dyn(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    tokens: &ThemeTokens,
    selected: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
    build_tool_button(
        id,
        label,
        tokens,
        selected,
        false,
        ButtonVariant::Normal,
        true,
        on_click,
    )
}

/// disabled 状態を明示できる小型ツールバーボタン。
pub fn compact_tool_button_disabled(
    id: &'static str,
    label: impl Into<SharedString>,
    tokens: &ThemeTokens,
    disabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
    build_tool_button(
        id,
        label,
        tokens,
        false,
        disabled,
        ButtonVariant::Normal,
        true,
        on_click,
    )
}

/// 小型（28px）のアイコンボタン。
pub fn compact_icon_tool_button(
    id: &'static str,
    icon: IconKind,
    aria_label: impl Into<SharedString>,
    tokens: &ThemeTokens,
    selected: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
    build_icon_button(
        id,
        icon,
        aria_label,
        tokens,
        selected,
        ButtonVariant::Normal,
        true,
        on_click,
    )
}

/// プライマリ／再生用のアイコンボタン（selected で accent 面 + on-accent）。
pub fn primary_icon_tool_button(
    id: &'static str,
    icon: IconKind,
    aria_label: impl Into<SharedString>,
    tokens: &ThemeTokens,
    selected: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
    build_icon_button(
        id,
        icon,
        aria_label,
        tokens,
        selected,
        ButtonVariant::Primary,
        false,
        on_click,
    )
}

/// ツールバーボタン（選択状態を持つ最小ボタン）。
///
/// A Quiet Console §4.2: 既定 raised/line、hover surface/muted、選択 accent-soft +
/// accent 枠 + accent 文字、押下 accent-soft + accent、focus-visible 2px accent。
pub fn tool_button(
    id: &'static str,
    label: impl Into<SharedString>,
    tokens: &ThemeTokens,
    selected: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
    build_tool_button(
        id,
        label,
        tokens,
        selected,
        false,
        ButtonVariant::Normal,
        false,
        on_click,
    )
}

/// ツールバー用の小型ボタン（高さ 28px、11px・500、quiet 基調）。
pub fn compact_tool_button(
    id: &'static str,
    label: impl Into<SharedString>,
    tokens: &ThemeTokens,
    selected: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
    build_tool_button(
        id,
        label,
        tokens,
        selected,
        false,
        ButtonVariant::Normal,
        true,
        on_click,
    )
}

/// プライマリ／再生ボタン（selected=true で accent 面 + on-accent）。
pub fn primary_tool_button(
    id: &'static str,
    label: impl Into<SharedString>,
    tokens: &ThemeTokens,
    selected: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
    build_tool_button(
        id,
        label,
        tokens,
        selected,
        false,
        ButtonVariant::Primary,
        false,
        on_click,
    )
}

/// 無効化状態のツールバーボタン（破線枠・muted・no pointer）。
pub fn disabled_tool_button(
    id: &'static str,
    label: impl Into<SharedString>,
    tokens: &ThemeTokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
    build_tool_button(
        id,
        label,
        tokens,
        false,
        true,
        ButtonVariant::Normal,
        false,
        on_click,
    )
}

/// タブ（選択時は text 600 + 下 2px accent）。
pub fn tab(
    id: &'static str,
    label: impl Into<SharedString>,
    tokens: &ThemeTokens,
    selected: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
    let t = *tokens;
    let fg = if selected { t.text } else { t.text_muted };
    let underline = if selected { t.accent } else { t.surface };
    let label: SharedString = label.into();
    let aria = label.clone();
    div()
        .id(id)
        .aria_label(aria)
        .aria_selected(selected)
        .cursor_pointer()
        .flex()
        .items_center()
        .h(px(dimensions::PANEL_HEADER_HEIGHT))
        .px(px(t.spacing_md))
        .font(ui_font_weight(if selected { 600.0 } else { 500.0 }))
        .text_size(px(t.font_size_sm))
        .text_color(rgb(fg))
        .border_b_2()
        .border_color(rgb(underline))
        .focusable()
        .focus_visible(move |style| style.border_2().border_color(rgb(t.accent)))
        .hover(move |style| style.text_color(rgb(t.text)))
        .on_click(on_click)
        .child(label)
}

/// 区切り線。
pub fn separator(tokens: &ThemeTokens) -> Div {
    div().w_full().h(px(1.0)).bg(rgb(tokens.border))
}

/// 小さなバッジ（状態表示用）。高さ 24px・11px mono。
pub fn badge(text: impl Into<SharedString>, tokens: &ThemeTokens) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(dimensions::TOGGLE_HEIGHT))
        .px(px(tokens.spacing_sm))
        .rounded(px(tokens.radius))
        .bg(rgb(tokens.surface_alt))
        .border_1()
        .border_color(rgb(tokens.border))
        .font(mono_font())
        .text_size(px(tokens.font_size_sm))
        .text_color(rgb(tokens.text_muted))
        .child(text.into())
}

/// パネルヘッダー（タイトル＋任意の右側要素）。高さ 44px。
pub fn panel_header(
    title: impl Into<SharedString>,
    tokens: &ThemeTokens,
    trailing: Option<Div>,
) -> Div {
    let mut header = div()
        .w_full()
        .h(px(dimensions::PANEL_HEADER_HEIGHT))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(tokens.spacing_sm))
        .px(px(tokens.spacing_md))
        .bg(rgb(tokens.surface))
        .border_b_1()
        .border_color(rgb(tokens.border))
        .child(
            div()
                .font(ui_font_weight(600.0))
                .text_size(px(tokens.font_size))
                .text_color(rgb(tokens.text))
                .child(title.into()),
        );
    if let Some(trailing) = trailing {
        header = header.child(div().flex_1()).child(trailing);
    }
    header
}

/// パネル面（背景・罫線を持つ入れ物）。
pub fn panel_surface(tokens: &ThemeTokens) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(rgb(tokens.background))
        .font(ui_font())
        .text_color(rgb(tokens.text))
}

/// ツールバー行（高さ 40px、wrap、gap 8px）。
pub fn toolbar_row(tokens: &ThemeTokens, children: Vec<gpui::Stateful<Div>>) -> Div {
    let mut r = div()
        .w_full()
        .min_h(px(dimensions::TOOLBAR_HEIGHT))
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(tokens.spacing_sm));
    for c in children {
        r = r.child(c);
    }
    r
}

/// 2 色を `alpha`（0..=1、前景の割合）で混ぜる（§4.2 バナーの 10% 混合面）。
pub fn mix_color(fg: u32, bg: u32, alpha: f32) -> u32 {
    let a = alpha.clamp(0.0, 1.0);
    let mix = |shift: u32| -> u32 {
        let f = ((fg >> shift) & 0xff) as f32;
        let b = ((bg >> shift) & 0xff) as f32;
        (f * a + b * (1.0 - a)).round() as u32
    };
    (mix(16) << 16) | (mix(8) << 8) | mix(0)
}

/// バナー種別（danger / warn / info）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerKind {
    Info,
    Warn,
    Danger,
}

impl BannerKind {
    fn color(self, tokens: &ThemeTokens) -> u32 {
        match self {
            BannerKind::Info => tokens.info,
            BannerKind::Warn => tokens.warn,
            BannerKind::Danger => tokens.danger,
        }
    }
    fn label(self) -> &'static str {
        match self {
            BannerKind::Info => "情報",
            BannerKind::Warn => "警告",
            BannerKind::Danger => "エラー",
        }
    }
    fn glyph(self) -> &'static str {
        match self {
            BannerKind::Info => "i",
            BannerKind::Warn => "!",
            BannerKind::Danger => "×",
        }
    }
}

/// 細い進捗バー（高さ 4px、track = border、fill = accent）。
pub fn progress_bar(fraction: f32, tokens: &ThemeTokens) -> Div {
    let pct = fraction.clamp(0.0, 1.0);
    div()
        .w_full()
        .h(px(4.0))
        .rounded(px(tokens.radius_pill))
        .bg(rgb(tokens.border))
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(relative(pct))
                .rounded(px(tokens.radius_pill))
                .bg(rgb(tokens.accent))
                .with_animation(
                    "kss-progress-fill",
                    Animation::new(tokens.motion.duration_small)
                        .with_easing(|t| 1.0 - (1.0 - t).powi(2)),
                    |el, delta| el.opacity(0.35 + 0.65 * delta),
                ),
        )
}

/// バナー（44px、10% 混合面＋枠＋アイコン＋ラベル。色だけに依存しない）。
///
/// 入場は 200ms ease-out（opacity + translateY -8→0）。GPUI の
/// `AnimationExt::with_animation` が `App::reduce_motion` を自動で尊重する。
pub fn banner(
    kind: BannerKind,
    message: impl Into<SharedString>,
    tokens: &ThemeTokens,
) -> impl IntoElement {
    let color = kind.color(tokens);
    let kind_idx = match kind {
        BannerKind::Info => 0_u8,
        BannerKind::Warn => 1_u8,
        BannerKind::Danger => 2_u8,
    };
    let face = div()
        .w_full()
        .min_h(px(dimensions::BANNER_HEIGHT))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(tokens.spacing_sm))
        .px(px(tokens.spacing_md))
        .py(px(tokens.spacing_xs))
        .bg(rgb(mix_color(color, tokens.surface_alt, 0.10)))
        .border_1()
        .border_color(rgb(mix_color(color, tokens.surface, 0.45)))
        .font(ui_font())
        .text_size(px(tokens.font_size_sm))
        .text_color(rgb(tokens.text))
        .child(
            div()
                .size(px(16.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(tokens.radius))
                .border_1()
                .border_color(rgb(color))
                .text_color(rgb(color))
                .font(mono_font())
                .child(kind.glyph()),
        )
        .child(
            div()
                .flex_none()
                .font(ui_font_weight(600.0))
                .text_color(rgb(color))
                .child(kind.label()),
        )
        .child(div().flex_1().child(message.into()));
    face.with_animation(
        ("kss-banner", kind_idx as usize),
        Animation::new(tokens.motion.duration_small).with_easing(|t: f32| 1.0 - (1.0 - t).powi(3)),
        |el, t| el.opacity(t).mt(px(-8.0 * (1.0 - t))),
    )
}

/// 空状態（面の余白、アイコンなしの見出し＋説明＋任意 CTA）。
/// 罫線カードは重ねず、パネルの surface 上に静かに中央寄せする。
pub fn empty_state(
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    tokens: &ThemeTokens,
) -> Div {
    let content = div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(tokens.spacing_sm))
        .child(
            div()
                .font(ui_font_weight(600.0))
                .text_size(px(tokens.font_size_title))
                .text_color(rgb(tokens.text))
                .child(title.into()),
        )
        .child(
            div()
                .font(ui_font())
                .text_size(px(tokens.font_size))
                .text_color(rgb(tokens.text_muted))
                .child(description.into()),
        );
    empty_state_shell(tokens).child(content)
}

/// 空状態（CTA 付き）。仕様 §5.2 の primary/secondary CTA を収める。
pub fn empty_state_with_actions(
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    tokens: &ThemeTokens,
    actions: Div,
) -> Div {
    let base = empty_state(title, description, tokens);
    base.child(truncate_actions(actions, tokens))
}

fn truncate_actions(actions: Div, tokens: &ThemeTokens) -> Div {
    div()
        .flex()
        .flex_row()
        .gap(px(tokens.spacing_sm))
        .child(actions)
}

fn empty_state_shell(tokens: &ThemeTokens) -> Div {
    div()
        .min_h(px(120.0))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(tokens.spacing_md))
        .p(px(tokens.spacing_md))
        .bg(rgb(tokens.surface))
        .font(ui_font())
}

/// エラー復旧カード（danger 10% 混合面＋枠＋アイコン＋「エラー」ラベル）。
pub fn error_card(
    title: impl Into<SharedString>,
    message: impl Into<SharedString>,
    tokens: &ThemeTokens,
    recovery: Option<Div>,
) -> Div {
    let mut card = div()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .px(px(tokens.spacing_md - 2.0))
        .py(px(tokens.spacing_sm))
        .rounded(px(tokens.radius_panel))
        .bg(rgb(mix_color(tokens.danger, tokens.surface_alt, 0.08)))
        .border_1()
        .border_color(rgb(mix_color(tokens.danger, tokens.surface, 0.45)))
        .font(ui_font())
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(tokens.spacing_sm))
                .child(
                    div()
                        .size(px(18.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(tokens.radius))
                        .border_1()
                        .border_color(rgb(tokens.danger))
                        .text_color(rgb(tokens.danger))
                        .font(mono_font())
                        .child("!"),
                )
                .child(
                    div()
                        .font(ui_font_weight(600.0))
                        .text_size(px(tokens.font_size_sm))
                        .text_color(rgb(tokens.danger))
                        .child("エラー"),
                )
                .child(
                    div()
                        .flex_1()
                        .font(ui_font_weight(600.0))
                        .text_size(px(tokens.font_size))
                        .text_color(rgb(tokens.text))
                        .child(title.into()),
                ),
        )
        .child(
            div()
                .font(ui_font())
                .text_size(px(tokens.font_size_sm))
                .text_color(rgb(tokens.text))
                .child(message.into()),
        );
    if let Some(recovery) = recovery {
        card = card.child(
            div()
                .flex()
                .flex_row()
                .gap(px(tokens.spacing_sm))
                .child(recovery),
        );
    }
    card
}

/// 最小フェーダー（縦 track、値 0..=1、フォーカスリング付き）。
/// 静かなクローム: 外枠を持たず 4px のレールと accent の thumb/塗りだけ。
pub fn fader(
    id: impl Into<gpui::ElementId>,
    tokens: &ThemeTokens,
    value: f32,
) -> gpui::Stateful<Div> {
    let value = value.clamp(0.0, 1.0);
    let track_h = 72.0_f32;
    let fill_h = (track_h * value).max(2.0);
    let t = *tokens;
    div()
        .id(id)
        .aria_label("フェーダー")
        .focusable()
        .focus_visible(move |style| style.border_2().border_color(rgb(t.accent)))
        .flex()
        .items_center()
        .justify_center()
        .w(px(16.0))
        .h(px(track_h + 8.0))
        .rounded(px(t.radius))
        .child(
            div()
                .w(px(4.0))
                .h(px(track_h))
                .flex()
                .flex_col()
                .justify_end()
                .rounded(px(t.radius_pill))
                .bg(rgb(t.border))
                .child(
                    div()
                        .w_full()
                        .h(px(fill_h))
                        .rounded(px(t.radius_pill))
                        .bg(rgb(t.accent)),
                ),
        )
}

/// 画面鍵盤の 1 鍵の表示仕様。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeySpec {
    pub black: bool,
    pub pressed: bool,
    pub label: Option<SharedString>,
}

/// 鍵の状態別色（`(bg, fg, border)`）。
pub fn key_colors(tokens: &ThemeTokens, black: bool, pressed: bool) -> (u32, u32, u32) {
    if pressed {
        (tokens.accent, tokens.on_accent, tokens.accent)
    } else if black {
        (tokens.key_black, tokens.key_white, tokens.border)
    } else {
        (tokens.key_white, tokens.key_black, tokens.border)
    }
}

/// 画面鍵盤の 1 鍵（最小。クリック処理は呼び出し側で付与する）。
pub fn keyboard_key(tokens: &ThemeTokens, black: bool, pressed: bool, label: Option<&str>) -> Div {
    let (bg, fg, border) = key_colors(tokens, black, pressed);
    let height = if black {
        dimensions::KEY_BLACK_HEIGHT
    } else {
        dimensions::KEY_WHITE_HEIGHT
    };
    let mut key = div()
        .flex_1()
        .h(px(height))
        .rounded(px(tokens.radius))
        .bg(rgb(bg))
        .border_1()
        .border_color(rgb(border))
        .flex()
        .flex_col()
        .items_center()
        .justify_end()
        .pb(px(tokens.spacing_xs))
        .font(mono_font())
        .text_size(px(tokens.font_size_sm))
        .text_color(rgb(fg));
    if let Some(label) = label {
        key = key.child(label.to_string());
    }
    key
}

/// 画面鍵盤の行（最小。15 白鍵＋10 黒鍵を横に並べる想定）。
pub fn keyboard(tokens: &ThemeTokens, keys: &[KeySpec]) -> Div {
    let mut row = div().flex().flex_row().items_start().gap(px(0.0));
    for key in keys {
        row = row.child(keyboard_key(
            tokens,
            key.black,
            key.pressed,
            key.label.as_deref(),
        ));
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_states_follow_a_console_spec() {
        let t = ThemeTokens::dark();
        let normal = button_colors(&t, false, ButtonVariant::Normal, false);
        assert_eq!(normal.bg, t.surface_alt);
        assert_eq!(normal.border, t.border);
        assert_eq!(normal.fg, t.text);
        assert_eq!(normal.hover_bg, t.surface);
        assert_eq!(normal.hover_border, t.text_muted);
        assert_eq!(normal.active_bg, t.accent_soft);
        assert_eq!(normal.active_border, t.accent);

        let selected = button_colors(&t, true, ButtonVariant::Normal, false);
        assert_eq!(selected.bg, t.accent_soft);
        assert_eq!(selected.border, t.accent);
        assert_eq!(selected.fg, t.accent);

        let primary = button_colors(&t, true, ButtonVariant::Primary, false);
        assert_eq!(primary.bg, t.accent);
        assert_eq!(primary.fg, t.on_accent);

        let disabled = button_colors(&t, false, ButtonVariant::Normal, true);
        assert_eq!(disabled.fg, t.text_muted);
        assert_eq!(disabled.border, t.border);
        assert_eq!(disabled.bg, t.surface);
    }

    #[test]
    fn banner_mix_is_10_percent_foreground() {
        let t = ThemeTokens::dark();
        let mixed = mix_color(t.danger, t.surface_alt, 0.10);
        // Roughly surface with a little danger; not equal to either pure color.
        assert_ne!(mixed, t.danger);
        assert_ne!(mixed, t.surface_alt);
        assert_eq!(mix_color(0xffffff, 0x000000, 0.0), 0x000000);
        assert_eq!(mix_color(0xffffff, 0x000000, 1.0), 0xffffff);
        assert_eq!(mix_color(0x808080, 0x808080, 0.5), 0x808080);
    }

    #[test]
    fn keyboard_key_colors_use_theme_tokens() {
        let t = ThemeTokens::dark();
        assert_eq!(
            key_colors(&t, false, false),
            (t.key_white, t.key_black, t.border)
        );
        assert_eq!(
            key_colors(&t, true, false),
            (t.key_black, t.key_white, t.border)
        );
        assert_eq!(
            key_colors(&t, false, true),
            (t.accent, t.on_accent, t.accent)
        );
        assert_eq!(
            key_colors(&t, true, true),
            (t.accent, t.on_accent, t.accent)
        );
    }
    #[test]
    fn motion_tokens_cover_120_200_300_and_progress_contract() {
        let t = ThemeTokens::dark();
        assert_eq!(
            t.motion.duration_micro,
            std::time::Duration::from_millis(120)
        );
        assert_eq!(
            t.motion.duration_small,
            std::time::Duration::from_millis(200)
        );
        assert_eq!(
            t.motion.duration_large,
            std::time::Duration::from_millis(300)
        );
        let _bar = progress_bar(0.45, &t);
    }
}
