//! 譜面 Canvas の表示変換（座標写像）とヒットテスト（GPUI 非依存）。
//!
//! 描画側（[`crate::canvas`]）とマウス入力側（`kss-app`）が同じ写像を
//! 共有するため、`CanvasTransform` でページ座標⇔Canvas 座標を往復させる。
//! ヒットテストはレイアウト結果（`kss-score-layout`）だけを参照するので、
//! GPUI を起動せず単体テストできる。

use kss_score_layout::{LayoutResult, MeasureLayout};
use kss_score_model::ScoreNoteId;

/// 表示中のページとスクロール量（ページ論理座標）・ズーム（フィット倍率比）。
#[derive(Debug, Clone, PartialEq)]
pub struct ScoreView {
    /// 表示ページ（0 始まり）。
    pub page: usize,
    /// 左上論理座標（ページ座標 px）。0,0 が既定位置。
    pub scroll_x: f64,
    pub scroll_y: f64,
    /// フィット倍率に対するズーム。1.0 = 従来のフィット表示。
    pub zoom: f64,
}

impl Default for ScoreView {
    fn default() -> Self {
        Self {
            page: 0,
            scroll_x: 0.0,
            scroll_y: 0.0,
            zoom: 1.0,
        }
    }
}

impl ScoreView {
    /// ページ総数（最低 1）。
    pub fn page_count(layout: &LayoutResult) -> usize {
        layout.pages.len().max(1)
    }

    /// ページ番号・スクロール・ズームをレイアウト範囲へクランプする。
    pub fn clamp_to_layout(&mut self, layout: &LayoutResult) {
        let count = Self::page_count(layout);
        self.page = self.page.min(count - 1);
        let w = layout.options.page_width.max(1.0);
        let h = layout.options.page_height.max(1.0);
        self.scroll_x = self.scroll_x.clamp(0.0, w);
        self.scroll_y = self.scroll_y.clamp(0.0, h);
        self.zoom = self.zoom.clamp(0.25, 4.0);
    }

    /// 指定ページへ切り替える（スクロールはリセット）。
    pub fn set_page(&mut self, layout: &LayoutResult, page: usize) {
        self.page = page.min(Self::page_count(layout) - 1);
        self.scroll_x = 0.0;
        self.scroll_y = 0.0;
    }

    /// 次ページ（末尾で停止）。切り替えたら新しいページを返す。
    pub fn next_page(&mut self, layout: &LayoutResult) -> usize {
        self.set_page(layout, self.page.saturating_add(1));
        self.page
    }

    /// 前ページ（先頭で停止）。
    pub fn prev_page(&mut self, layout: &LayoutResult) -> usize {
        self.set_page(layout, self.page.saturating_sub(1));
        self.page
    }

    /// 論理座標でスクロールする（ページ範囲へクランプ）。
    pub fn scroll_by(&mut self, layout: &LayoutResult, dx: f64, dy: f64) {
        self.scroll_x += dx;
        self.scroll_y += dy;
        self.clamp_to_layout(layout);
    }

    /// ズーム倍率を変更する（0.25..=4.0 にクランプ）。
    pub fn set_zoom(&mut self, zoom: f64) {
        if zoom.is_finite() && zoom > 0.0 {
            self.zoom = zoom.clamp(0.25, 4.0);
        }
    }

    /// ズームを相対倍率で変更する。
    pub fn zoom_by(&mut self, factor: f64) {
        self.set_zoom(self.zoom * factor);
    }

    /// カーソルが見えるようページとスクロールを追従させる。
    /// `visible_w` / `visible_h` は表示領域の論理サイズ（ページ座標 px）。
    pub fn ensure_cursor_visible(
        &mut self,
        layout: &LayoutResult,
        cursor_page: usize,
        cursor_x: f64,
        cursor_y: f64,
        visible_w: f64,
        visible_h: f64,
    ) {
        if cursor_page != self.page {
            self.set_page(layout, cursor_page);
        }
        let margin = 2.0 * layout.options.staff_space;
        let vw = visible_w.max(1.0);
        let vh = visible_h.max(1.0);
        if cursor_x < self.scroll_x + margin {
            self.scroll_x = (cursor_x - margin).max(0.0);
        } else if cursor_x > self.scroll_x + vw - margin {
            self.scroll_x = (cursor_x - vw + margin).max(0.0);
        }
        if cursor_y < self.scroll_y + margin {
            self.scroll_y = (cursor_y - margin).max(0.0);
        } else if cursor_y > self.scroll_y + vh - margin {
            self.scroll_y = (cursor_y - vh + margin).max(0.0);
        }
        self.clamp_to_layout(layout);
    }

    /// Canvas 描画領域から座標写像を求める。
    pub fn transform(
        &self,
        bounds_x: f64,
        bounds_y: f64,
        bounds_w: f64,
        bounds_h: f64,
        layout: &LayoutResult,
    ) -> CanvasTransform {
        CanvasTransform::from_view(self, bounds_x, bounds_y, bounds_w, bounds_h, layout)
    }
}

/// ページ座標 ⇔ Canvas 座標の写像。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanvasTransform {
    /// ページ原点 (0,0) の Canvas 座標。
    pub origin_x: f64,
    pub origin_y: f64,
    /// ページ座標 1px あたりの Canvas px。
    pub scale: f64,
    pub page: usize,
}

impl CanvasTransform {
    /// 領域へページ全体をフィットさせる倍率（従来描画と同一）。
    /// 画面幅に合わせたフィット倍率（A Quiet Console Score）。
    ///
    /// ページ高さが表示領域を超える場合は幅フィットを優先し、縦はスクロール／
    /// ページ切替で読む。ページ全体が収まる場合は従来どおり高さにも収まる。
    /// 引数 `bounds_h` / `page_h` は互換のため保持する。
    pub fn fit_scale(bounds_w: f64, _bounds_h: f64, page_w: f64, _page_h: f64) -> f64 {
        if page_w <= 0.0 || bounds_w <= 0.0 {
            return 1.0;
        }
        (bounds_w / page_w).max(0.05)
    }

    /// ビュー（ページ・スクロール・ズーム）から写像を作る。
    /// スクロール 0・ズーム 1 では従来のフィット＋中央寄せと一致する。
    pub fn from_view(
        view: &ScoreView,
        bounds_x: f64,
        bounds_y: f64,
        bounds_w: f64,
        bounds_h: f64,
        layout: &LayoutResult,
    ) -> Self {
        let page_w = layout.options.page_width.max(1.0);
        let page_h = layout.options.page_height.max(1.0);
        let fit = Self::fit_scale(bounds_w, bounds_h, page_w, page_h);
        let scale = (fit * view.zoom.max(0.05)).max(0.05);
        let base_x = bounds_x + (bounds_w - page_w * scale).max(0.0) * 0.5;
        // 縦に収まらないときは中央寄せで上下を切らず、ページ上端から表示する。
        let base_y = if page_h * scale > bounds_h {
            bounds_y + (bounds_h - page_h * scale).min(0.0) * 0.0
        } else {
            bounds_y + (bounds_h - page_h * scale) * 0.5
        };
        Self {
            origin_x: base_x - view.scroll_x * scale,
            origin_y: base_y - view.scroll_y * scale,
            scale,
            page: view.page,
        }
    }

    /// ページ座標 → Canvas 座標。
    pub fn to_canvas(&self, page_x: f64, page_y: f64) -> (f64, f64) {
        (
            self.origin_x + page_x * self.scale,
            self.origin_y + page_y * self.scale,
        )
    }

    /// Canvas 座標 → ページ座標。
    pub fn from_canvas(&self, canvas_x: f64, canvas_y: f64) -> (f64, f64) {
        (
            (canvas_x - self.origin_x) / self.scale,
            (canvas_y - self.origin_y) / self.scale,
        )
    }
}

/// ページ座標上の音符ヒットテスト。指定ページ上の符頭中心から
/// 許容範囲内（x: 1.8 staff spaces、y: 1.4 staff spaces）で最も近い音符を返す。
pub fn hit_test_note(
    layout: &LayoutResult,
    page: usize,
    page_x: f64,
    page_y: f64,
) -> Option<ScoreNoteId> {
    let sp = layout.options.staff_space.max(0.1);
    let tol_x = 1.8 * sp;
    let tol_y = 1.4 * sp;
    let mut best: Option<(ScoreNoteId, f64)> = None;
    for n in &layout.notes {
        if n.page != page {
            continue;
        }
        let dx = (n.x - page_x) / tol_x;
        let dy = (n.y - page_y) / tol_y;
        let d2 = dx * dx + dy * dy;
        if d2 <= 1.0 && best.is_none_or(|(_, bd)| d2 < bd) {
            best = Some((n.note_id, d2));
        }
    }
    best.map(|(id, _)| id)
}

/// ページ矩形（左上・右下、順序は問わない）内の符頭中心を持つ音符を返す。
pub fn hit_test_notes_in_rect(
    layout: &LayoutResult,
    page: usize,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
) -> Vec<ScoreNoteId> {
    let (lox, hix) = (x1.min(x2), x1.max(x2));
    let (loy, hiy) = (y1.min(y2), y1.max(y2));
    let mut out: Vec<ScoreNoteId> = layout
        .notes
        .iter()
        .filter(|n| n.page == page && n.x >= lox && n.x <= hix && n.y >= loy && n.y <= hiy)
        .map(|n| n.note_id)
        .collect();
    out.sort_by_key(|id| id.as_u64());
    out.dedup();
    out
}

/// ページ座標を含む小節。y は段の範囲（上下の余白含む）で絞り、
/// 該当が無ければ x 範囲だけで最も近い小節へフォールバックする。
pub fn hit_test_measure(
    layout: &LayoutResult,
    page: usize,
    page_x: f64,
    page_y: f64,
) -> Option<&MeasureLayout> {
    let sp = layout.options.staff_space.max(0.1);
    let in_y = |m: &MeasureLayout| {
        let top = m.staff_tops.first().copied().unwrap_or(0.0) - 3.0 * sp;
        let bottom = m.staff_tops.last().copied().unwrap_or(0.0) + 4.0 * sp + 3.0 * sp;
        page_y >= top && page_y <= bottom
    };
    let mut fallback: Option<&MeasureLayout> = None;
    let mut fallback_dist = f64::INFINITY;
    for m in &layout.measures {
        if m.page != page {
            continue;
        }
        if page_x >= m.x && page_x < m.x + m.width {
            if in_y(m) {
                return Some(m);
            }
            if fallback.is_none() {
                fallback = Some(m);
            }
        }
        let dist = if page_x < m.x {
            m.x - page_x
        } else {
            page_x - (m.x + m.width)
        };
        if dist < fallback_dist {
            fallback_dist = dist;
            fallback = Some(m);
        }
    }
    fallback
}

/// 小節の x 座標からティックを求める（`cursor_at_tick` の線形補間の逆写像）。
pub fn tick_at_measure_x(measure: &MeasureLayout, page_x: f64) -> i64 {
    let start = measure.content_x;
    let end = (measure.x + measure.width).max(start + 1.0);
    let frac = ((page_x - start) / (end - start)).clamp(0.0, 1.0);
    let span = (measure.tick_end - measure.tick_start).max(0);
    measure.tick_start + (frac * span as f64).round() as i64
}

/// ティックをグリッドへスナップする（四捨五入）。grid <= 0 ならそのまま。
pub fn snap_tick(tick: i64, grid: i64) -> i64 {
    if grid <= 0 {
        return tick;
    }
    let q = tick.div_euclid(grid);
    let r = tick.rem_euclid(grid);
    if r * 2 >= grid {
        (q + 1) * grid
    } else {
        q * grid
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_layout() -> LayoutResult {
        LayoutResult {
            options: kss_score_layout::LayoutOptions::default(),
            pages: vec![kss_score_layout::PageLayout {
                index: 0,
                width: 900.0,
                height: 1200.0,
                system_indices: vec![],
            }],
            systems: vec![],
            measures: vec![],
            glyphs: vec![],
            lines: vec![],
            curves: vec![],
            texts: vec![],
            notes: vec![],
        }
    }

    #[test]
    fn transform_roundtrips_and_fit_matches_legacy() {
        let layout = empty_layout();
        let view = ScoreView {
            page: 0,
            scroll_x: 120.0,
            scroll_y: 40.0,
            zoom: 2.0,
        };
        let t = CanvasTransform::from_view(&view, 10.0, 20.0, 900.0, 600.0, &layout);
        for (x, y) in [(0.0, 0.0), (900.0, 1200.0), (123.4, 567.8)] {
            let (cx, cy) = t.to_canvas(x, y);
            let (bx, by) = t.from_canvas(cx, cy);
            assert!((bx - x).abs() < 1e-9 && (by - y).abs() < 1e-9);
        }
        // スクロール 0・ズーム 1 は従来のフィット＋中央寄せ。
        let t0 = ScoreView::default().transform(0.0, 0.0, 900.0, 1200.0, &layout);
        assert_eq!(t0.to_canvas(0.0, 0.0), (0.0, 0.0));
        assert_eq!(t0.to_canvas(900.0, 1200.0), (900.0, 1200.0));
    }

    #[test]
    fn fit_scale_prefers_width_and_tall_page_tops_out() {
        let layout = empty_layout();
        // 900x1200 のページを 700x500 の領域へ: 幅フィット = 700/900。
        assert!(
            (CanvasTransform::fit_scale(700.0, 500.0, 900.0, 1200.0) - 700.0 / 900.0).abs() < 1e-9
        );
        let t = ScoreView::default().transform(0.0, 0.0, 700.0, 500.0, &layout);
        assert!((t.scale - 700.0 / 900.0).abs() < 1e-9);
        assert_eq!(t.to_canvas(0.0, 0.0), (0.0, 0.0));
        // ページ全体が収まる場合は中央寄せを維持する。
        let centered = ScoreView::default().transform(0.0, 0.0, 900.0, 1200.0, &layout);
        assert_eq!(centered.to_canvas(900.0, 1200.0), (900.0, 1200.0));
        let wide = ScoreView::default().transform(0.0, 0.0, 1800.0, 1200.0, &layout);
        assert!((wide.scale - 2.0).abs() < 1e-9);
        assert!((wide.to_canvas(0.0, 0.0).0 - 0.0).abs() < 1e-9);
    }

    #[test]
    fn snap_and_tick_at_measure_x() {
        assert_eq!(snap_tick(0, 120), 0);
        assert_eq!(snap_tick(59, 120), 0);
        assert_eq!(snap_tick(60, 120), 120);
        assert_eq!(snap_tick(480 + 61, 120), 600);
        let m = MeasureLayout {
            id: kss_score_model::MeasureId::from_raw(1),
            part_id: kss_score_model::PartId::from_raw(1),
            index: 0,
            page: 0,
            system: 0,
            x: 100.0,
            width: 200.0,
            content_x: 150.0,
            tick_start: 0,
            tick_end: 1920,
            staff_tops: vec![100.0],
        };
        assert_eq!(tick_at_measure_x(&m, 150.0), 0);
        assert_eq!(tick_at_measure_x(&m, 300.0), 1920);
        assert_eq!(tick_at_measure_x(&m, 0.0), 0);
    }

    #[test]
    fn view_page_and_cursor_follow_clamp() {
        let mut layout = empty_layout();
        layout.pages.push(kss_score_layout::PageLayout {
            index: 1,
            width: 900.0,
            height: 1200.0,
            system_indices: vec![],
        });
        let mut view = ScoreView::default();
        assert_eq!(view.next_page(&layout), 1);
        assert_eq!(view.next_page(&layout), 1, "末尾で停止");
        assert_eq!(view.prev_page(&layout), 0);
        view.ensure_cursor_visible(&layout, 1, 850.0, 100.0, 900.0, 1200.0);
        assert_eq!(view.page, 1, "カーソルのページへ追従");
        view.set_page(&layout, 99);
        assert_eq!(view.page, 1);
    }
}
