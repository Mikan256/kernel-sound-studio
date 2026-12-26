//! 最小プリミティブ（GPUI 要素）。
//!
//! トークンだけを入力として取り、色・余白・角丸を一貫させる。
//! 高度な部品（DockArea 等）は `gpui-component` をシェル側で使い、
//! ここではカスタム描画に必要な最小限だけを提供する。

use gpui::{
    App, ClickEvent, Div, InteractiveElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px, rgb,
};

use crate::tokens::ThemeTokens;

/// テキストの役割。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKind {
    /// 本文。
    Body,
    /// 補助（小・薄色）。
    Muted,
    /// 見出し。
    Title,
}

/// ラベル要素を作る。
pub fn text_label(text: impl Into<SharedString>, tokens: &ThemeTokens, kind: TextKind) -> Div {
    let (size, color) = match kind {
        TextKind::Body => (tokens.font_size, tokens.text),
        TextKind::Muted => (tokens.font_size_sm, tokens.text_muted),
        TextKind::Title => (tokens.font_size_title, tokens.text),
    };
    div()
        .text_size(px(size))
        .text_color(rgb(color))
        .child(text.into())
}

/// ツールバーボタン（選択状態を持つ最小ボタン）。
pub fn tool_button(
    id: &'static str,
    label: impl Into<SharedString>,
    tokens: &ThemeTokens,
    selected: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
    let (bg, fg) = if selected {
        (tokens.accent, tokens.background)
    } else {
        (tokens.surface, tokens.text)
    };
    let hover_bg = if selected {
        tokens.accent
    } else {
        tokens.surface_alt
    };
    div()
        .id(id)
        .cursor_pointer()
        .px(px(tokens.spacing_sm))
        .py(px(tokens.spacing_xs))
        .rounded(px(tokens.radius))
        .bg(rgb(bg))
        .border_1()
        .border_color(rgb(tokens.border))
        .text_size(px(tokens.font_size))
        .text_color(rgb(fg))
        .hover(move |this| this.bg(rgb(hover_bg)))
        .on_click(on_click)
        .child(label.into())
}

/// 区切り線。
pub fn separator(tokens: &ThemeTokens) -> Div {
    div().w_full().h(px(1.0)).bg(rgb(tokens.border))
}

/// 小さなバッジ（状態表示用）。
pub fn badge(text: impl Into<SharedString>, tokens: &ThemeTokens) -> Div {
    div()
        .px(px(tokens.spacing_sm))
        .py(px(tokens.spacing_xs))
        .rounded(px(tokens.radius))
        .bg(rgb(tokens.surface_alt))
        .border_1()
        .border_color(rgb(tokens.border))
        .text_size(px(tokens.font_size_sm))
        .text_color(rgb(tokens.text_muted))
        .child(text.into())
}

/// パネルヘッダー（タイトル＋任意の右側要素）。
pub fn panel_header(
    title: impl Into<SharedString>,
    tokens: &ThemeTokens,
    trailing: Option<Div>,
) -> Div {
    let mut header = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .px(px(tokens.spacing_md))
        .py(px(tokens.spacing_sm))
        .bg(rgb(tokens.surface_alt))
        .border_b_1()
        .border_color(rgb(tokens.border))
        .child(text_label(title, tokens, TextKind::Title));
    if let Some(trailing) = trailing {
        header = header.child(gpui::div().flex_1()).child(trailing);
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
        .text_color(rgb(tokens.text))
}
