//! GPUI ネイティブ Canvas 描画（kss-score-layout の配置結果を描くだけ）。
//!
//! レイアウト判断はすべて `kss-score-layout` 側で完了している。
//! ここでは
//! - 五線・小節線・符幹・ビーム・加線を GPUI の quad で、
//! - 符頭・休符・クレフ・調号・拍子・強弱・付点・臨時記号を Bravura (SMuFL) の
//!   `TextSystem` シェーピングで、
//! - タイ・スラーをベジェ曲線の分割で、
//! - 歌詞・テンポ・小節番号をシステムフォントで、
//! - 選択音符のハイライトと再生カーソルを重ねる。
//!
//! Bravura フォント本体は `assets/fonts/Bravura.otf`（OFL 1.1）から
//! [`crate::font`] が埋め込み、起動時（および本 Canvas の初回描画時に
//! 未登録なら）に GPUI テキストシステムへ登録する。登録済みなら
//! SMuFL グリフを実フォントでシェーピング描画し、符頭の矩形オーバーレイは
//! 描かない。未登録・登録失敗時も panic せず、符頭だけ矩形で代替する
//! フォールバックになり、レイアウト／編集／再生／MusicXML はすべて
//! ヘッドレスで成立する。
//!
//! グリフのフォントサイズはレイアウト計測表と整合させる:
//! `PlacedGlyph.em_px`（= staff space × 4、1 em = 4 staff spaces / SMuFL）を
//! そのままエミュサイズとしてシェーピングし、原点は配置済みグリフの
//! 左端・ベースライン（`x` / `y`）に置く。

use std::cell::RefCell;

use gpui::{
    App, Bounds, DecorationRun, Font, Hsla, PathBuilder, Pixels, TextAlign, TextRun, Window, fill,
    font, point, px, rgb, size,
};
use kss_score_layout::{GlyphRole, LayoutCursor, LayoutResult, LineKind, PlacedGlyph, TextRole};
use kss_score_model::ScoreNoteId;
use kss_ui::{FONT_UI, ThemeTokens};
use ttf_parser::{Face, OutlineBuilder};

use crate::state::ScoreEditorState;
use crate::viewport::ScoreView;

/// Canvas へ渡す描画データ（状態からスナップショットを取る）。
#[derive(Debug, Clone, PartialEq)]
pub struct ScoreCanvasData {
    pub layout: LayoutResult,
    pub selected_note: Option<ScoreNoteId>,
    /// 複数選択（無ければ primary のみ相当）。ハイライト表示用。
    pub selected_notes: Vec<ScoreNoteId>,
    pub cursor: Option<LayoutCursor>,
    pub lyric_preview: Option<(ScoreNoteId, String)>,
    pub page: usize,
    /// 表示ページ・スクロール・ズーム（[`ScoreEditorState::view`] の写像）。
    pub view: ScoreView,
}

impl ScoreCanvasData {
    /// 譜面コンテナ状態から描画用データを作る。
    pub fn from_state(state: &ScoreEditorState) -> Self {
        let lyric_preview = state
            .lyric_input()
            .map(|l| (l.note_id, format!("{}{}", l.committed, l.composition)));
        let view = state.view().clone();
        Self {
            layout: state.layout().clone(),
            selected_note: state.selected_note(),
            selected_notes: {
                let mut v = state.selected_notes();
                if v.is_empty()
                    && let Some(id) = state.selected_note()
                {
                    v.push(id);
                }
                v
            },
            cursor: Some(state.playback_cursor()),
            lyric_preview,
            page: view.page,
            view,
        }
    }

    /// 表示ページを指定する。
    pub fn with_page(mut self, page: usize) -> Self {
        self.page = page;
        self.view.page = page;
        self
    }
}

fn color_u32_to_hsla(color: u32) -> Hsla {
    rgb(color).into()
}

fn paint_quad(window: &mut Window, x: f32, y: f32, w: f32, h: f32, color: u32) {
    window.paint_quad(fill(
        Bounds {
            origin: point(px(x), px(y)),
            size: size(px(w.max(0.5)), px(h.max(0.5))),
        },
        rgb(color),
    ));
}

fn paint_line_shape(
    window: &mut Window,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    thickness: f32,
    color: u32,
) {
    let dx = (x2 - x1).abs();
    let dy = (y2 - y1).abs();
    if dy <= dx {
        let x = x1.min(x2);
        let y = (y1 + y2) * 0.5 - thickness * 0.5;
        paint_quad(window, x, y, dx.max(thickness), thickness, color);
    } else {
        let x = (x1 + x2) * 0.5 - thickness * 0.5;
        let y = y1.min(y2);
        paint_quad(window, x, y, thickness, dy.max(thickness), color);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_text(
    window: &mut Window,
    cx: &mut App,
    text: &str,
    x: f32,
    baseline_y: f32,
    font_size: f32,
    font_family: &str,
    bold: bool,
    color: Hsla,
) {
    if text.is_empty() {
        return;
    }
    let mut f: Font = font(font_family.to_string());
    if bold {
        f = f.bold();
    }
    let run = TextRun {
        len: text.len(),
        font: f,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let layout = window
        .text_system()
        .layout_line(text, px(font_size), &[run], None);
    let line_height = layout.ascent + layout.descent;
    let origin = point(px(x), px(baseline_y) - layout.ascent);
    let decor = [DecorationRun {
        len: text.len() as u32,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }];
    let _ = layout.paint(
        origin,
        line_height,
        TextAlign::Left,
        None,
        &decor,
        window,
        cx,
    );
}

thread_local! {
    /// 同梱 Bravura (OFL) のパース結果。SMuFL グリフは GPUI のテキスト
    /// フォールバック（Latin 'm' を持つフォントのみを主書体に許可する）を
    /// 経由せず、OTF アウトラインを直接 Canvas の Path として塗る。
    static BRAVURA_FACE: RefCell<Option<Face<'static>>> =
        RefCell::new(Face::parse(crate::font::BRAVURA_FONT_BYTES, 0).ok());
}

struct GpuiOutline<'a> {
    path: &'a mut PathBuilder,
    x: f32,
    baseline_y: f32,
    unit_scale: f32,
}

impl GpuiOutline<'_> {
    fn map(&self, gx: f32, gy: f32) -> gpui::Point<Pixels> {
        point(
            px(self.x + gx * self.unit_scale),
            px(self.baseline_y - gy * self.unit_scale),
        )
    }
}

impl OutlineBuilder for GpuiOutline<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.move_to(self.map(x, y));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.path.line_to(self.map(x, y));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.path.curve_to(self.map(x, y), self.map(x1, y1));
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.path
            .cubic_bezier_to(self.map(x, y), self.map(x1, y1), self.map(x2, y2));
    }
    fn close(&mut self) {
        self.path.close();
    }
}

/// Bravura OTF のグリフアウトラインを直接 Path として塗る。
/// 成功したら true、フェイス/グリフ不在なら false（符頭は矩形代替）。
fn paint_glyph(
    window: &mut Window,
    glyph: &PlacedGlyph,
    x: f32,
    baseline_y: f32,
    scale: f32,
    color: Hsla,
) -> bool {
    BRAVURA_FACE.with(|cell| {
        let borrow = cell.borrow();
        let Some(face) = borrow.as_ref() else {
            return false;
        };
        let Some(glyph_id) = face.glyph_index(glyph.code) else {
            return false;
        };
        let units_per_em = face.units_per_em() as f32;
        if units_per_em <= 0.0 {
            return false;
        }
        let font_size = (glyph.em_px as f32 * scale).max(1.0);
        let mut builder = PathBuilder::fill();
        let mut outline = GpuiOutline {
            path: &mut builder,
            x,
            baseline_y,
            unit_scale: font_size / units_per_em,
        };
        if face.outline_glyph(glyph_id, &mut outline).is_none() {
            return false;
        }
        if let Ok(path) = builder.build() {
            window.paint_path(path, color);
            true
        } else {
            false
        }
    })
}

/// Canvas に 1 ページを描く。`bounds` は描画可能領域。
pub fn paint_score_canvas(
    window: &mut Window,
    cx: &mut App,
    bounds: Bounds<Pixels>,
    data: &ScoreCanvasData,
    tokens: &ThemeTokens,
) {
    let layout = &data.layout;
    let page_w = layout.options.page_width as f32;
    let page_h = layout.options.page_height as f32;
    let bw = bounds.size.width / px(1.0);
    let bh = bounds.size.height / px(1.0);
    // 座標写像は viewport と共有する（マウスヒットテストと同一変換）。
    // ページは data.page を正とし、ズーム／スクロールは data.view から取る。
    let mut view = data.view.clone();
    view.page = data.page;
    let transform = view.transform(
        (bounds.origin.x / px(1.0)) as f64,
        (bounds.origin.y / px(1.0)) as f64,
        bw as f64,
        bh as f64,
        layout,
    );
    let scale = transform.scale as f32;
    let page_x = transform.origin_x as f32;
    let page_y = transform.origin_y as f32;

    // A Quiet Console: 譜面ページはテーマの `--raised` 面、罫線・本文はトークンに従う。
    let paper = tokens.surface_alt;
    let ink = tokens.text;
    let ledger_ink = tokens.text_muted;

    let tx = |x: f64| page_x + x as f32 * scale;
    let ty = |y: f64| page_y + y as f32 * scale;

    paint_quad(
        window,
        page_x,
        page_y,
        page_w * scale,
        page_h * scale,
        paper,
    );

    // 選択音符のハイライト（符頭の後ろ）。複数選択時は全件を描く。
    let highlighted: Vec<ScoreNoteId> = if data.selected_notes.is_empty() {
        data.selected_note.into_iter().collect()
    } else {
        data.selected_notes.clone()
    };
    for sel in &highlighted {
        if let Some(n) = layout.notes.iter().find(|note| note.note_id == *sel) {
            let sp = layout.options.staff_space as f32 * scale;
            paint_quad(
                window,
                tx(n.x) - sp * 1.6,
                ty(n.y) - sp * 1.1,
                sp * 3.2,
                sp * 2.2,
                tokens.selection,
            );
        }
    }

    // 線分（五線・小節線・符幹・ビーム・加線）。
    for line in &layout.lines {
        if line.page != data.page {
            continue;
        }
        let color = match line.kind {
            LineKind::Ledger => ledger_ink,
            _ => ink,
        };
        let thickness = (line.thickness as f32 * scale).max(1.0);
        paint_line_shape(
            window,
            tx(line.x1),
            ty(line.y1),
            tx(line.x2),
            ty(line.y2),
            thickness,
            color,
        );
    }

    // 曲線（タイ・スラー）。
    for curve in &layout.curves {
        if curve.page != data.page {
            continue;
        }
        let sp = layout.options.staff_space as f32 * scale;
        let (x1, y1, x2, y2) = (tx(curve.x1), ty(curve.y1), tx(curve.x2), ty(curve.y2));
        let arch = if y1 <= y2 { -1.4 * sp } else { 1.4 * sp };
        let ctrl = ((x1 + x2) * 0.5, (y1 + y2) * 0.5 + arch);
        let mut prev = (x1, y1);
        for i in 1..=20 {
            let t = i as f32 / 20.0;
            let mt = 1.0 - t;
            let x = mt * mt * x1 + 2.0 * mt * t * ctrl.0 + t * t * x2;
            let y = mt * mt * y1 + 2.0 * mt * t * ctrl.1 + t * t * y2;
            paint_line_shape(
                window,
                prev.0,
                prev.1,
                x,
                y,
                (curve.thickness as f32 * scale).max(1.0),
                ink,
            );
            prev = (x, y);
        }
    }

    // SMuFL グリフ: 同梱 Bravura の OTF アウトラインを Canvas Path へ直接描く。
    // GPUI のテキストシェーピングは Latin 'm' を持たない SMuFL フォントを
    // 主書体として採用しないため、字形は OTF から自前で取り出す。
    for g in &layout.glyphs {
        if g.page != data.page {
            continue;
        }
        let color = match g.role {
            GlyphRole::Dynamic => tokens.accent,
            _ => ink,
        };
        let painted = paint_glyph(window, g, tx(g.x), ty(g.y), scale, color_u32_to_hsla(color));
        // フォント／アウトライン不在時のみ符頭を矩形で代替する。
        if !painted && g.role == GlyphRole::Notehead {
            let sp = layout.options.staff_space as f32 * scale;
            let cx_g = tx(g.x) + g.advance_px as f32 * scale * 0.5;
            let cy_g = ty(g.y);
            paint_quad(
                window,
                cx_g - sp * 0.55,
                cy_g - sp * 0.36,
                sp * 1.1,
                sp * 0.72,
                color,
            );
        }
    }

    // テキスト（歌詞・テンポ・小節番号・タイトル）。
    for t in &layout.texts {
        if t.page != data.page {
            continue;
        }
        let col = ink;
        paint_text(
            window,
            cx,
            &t.text,
            tx(t.x),
            ty(t.y),
            (t.size_px as f32 * scale).max(6.0),
            FONT_UI,
            matches!(t.role, TextRole::Title),
            color_u32_to_hsla(col),
        );
    }

    // 歌詞 IME の未確定文字列プレビュー。
    if let Some((note_id, text)) = &data.lyric_preview
        && let Some(n) = layout.notes.iter().find(|n| n.note_id == *note_id)
    {
        let sp = layout.options.staff_space as f32 * scale;
        paint_text(
            window,
            cx,
            text,
            tx(n.x) - sp * 1.5,
            ty(n.y) + sp * 9.0,
            12.0_f32.max(sp * 1.2),
            FONT_UI,
            false,
            color_u32_to_hsla(tokens.accent),
        );
    }

    // 再生カーソル。
    if let Some(cursor) = data.cursor
        && cursor.page == data.page
    {
        // 1 小節目先頭ではクレフ/拍子記号に重ならないよう少し右へ寄せる。
        let nudge = if cursor.tick == 0 {
            layout.options.staff_space as f32 * scale * 0.45
        } else {
            0.0
        };
        let x = tx(cursor.x) + nudge;
        if let Some(sys) = layout.systems.get(cursor.system) {
            let top = ty(sys.y) - 8.0 * scale;
            let bottom = ty(sys.y + sys.height) + 8.0 * scale;
            paint_quad(window, x - 1.5, top, 3.0, bottom - top, tokens.playhead);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ttf_parser::GlyphId;

    #[derive(Default)]
    struct CountingOutline {
        segments: usize,
    }

    impl OutlineBuilder for CountingOutline {
        fn move_to(&mut self, _: f32, _: f32) {
            self.segments += 1;
        }
        fn line_to(&mut self, _: f32, _: f32) {
            self.segments += 1;
        }
        fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {
            self.segments += 1;
        }
        fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {
            self.segments += 1;
        }
        fn close(&mut self) {
            self.segments += 1;
        }
    }

    #[test]
    fn bundled_bravura_outlines_smuel_glyphs_directly() {
        let face = Face::parse(crate::font::BRAVURA_FONT_BYTES, 0).expect("parse Bravura OTF");
        assert_eq!(face.units_per_em(), 1000);
        for ch in [
            kss_score_layout::smuel::cp::G_CLEF,
            kss_score_layout::smuel::cp::F_CLEF,
            kss_score_layout::smuel::cp::TIME_SIG_4,
            kss_score_layout::smuel::cp::NOTEHEAD_BLACK,
        ] {
            let gid: GlyphId = face.glyph_index(ch).expect("SMuFL glyph in cmap");
            let mut outline = CountingOutline::default();
            assert!(face.outline_glyph(gid, &mut outline).is_some());
            assert!(
                outline.segments > 2,
                "{ch:?} outline has {} segments",
                outline.segments
            );
        }
    }
}
