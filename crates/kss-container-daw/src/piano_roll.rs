//! ピアノロールの表示モデル（純関数・ヘッドレス）。
//!
//! 編集そのものは `kss-core` のコマンド経由で行い、ここではノートの一覧と
//! ビューポート写像（ティック→x、音高→y）だけを扱う。

use kss_core::{ClipId, NoteId, TickPos};

/// ピアノロールに表示する 1 ノート。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PianoRollNote {
    /// ノート ID。
    pub id: NoteId,
    /// 所属 MIDI クリップ。
    pub clip_id: ClipId,
    /// 開始ティック。
    pub start_tick: TickPos,
    /// 長さ（ティック）。
    pub length_ticks: u64,
    /// MIDI 音高（0..=127）。
    pub pitch: u8,
    /// ベロシティ（1..=127）。
    pub velocity: u8,
    /// 選択中か。
    pub selected: bool,
}

impl PianoRollNote {
    /// 終了ティック。
    pub fn end_tick(&self) -> TickPos {
        TickPos(
            self.start_tick
                .get()
                .saturating_add(self.length_ticks as i64),
        )
    }
}

/// ピアノロールのビューポート設定。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PianoRollViewport {
    /// 左端のティック。
    pub min_tick: i64,
    /// 右端のティック（`min_tick` より大きい）。
    pub max_tick: i64,
    /// 下端の音高（含む）。
    pub min_pitch: u8,
    /// 上端の音高（含む）。
    pub max_pitch: u8,
    /// 描画領域の幅。
    pub width: f64,
    /// 描画領域の高さ。
    pub height: f64,
}

impl PianoRollViewport {
    /// 妥当なビューポートか。
    pub fn is_valid(&self) -> bool {
        self.min_tick < self.max_tick
            && self.min_pitch <= self.max_pitch
            && self.max_pitch <= 127
            && self.width > 0.0
            && self.height > 0.0
            && self.width.is_finite()
            && self.height.is_finite()
    }
}

/// 描画矩形（ピクセル座標、左上原点）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoteRect {
    /// 対象ノート。
    pub id: NoteId,
    /// 左端 x。
    pub x: f64,
    /// 上端 y。
    pub y: f64,
    /// 幅。
    pub width: f64,
    /// 高さ。
    pub height: f64,
    /// 音高。
    pub pitch: u8,
}

/// ノート列をビューポートへ写像する。範囲外のノートは省略する。
pub fn layout_notes(notes: &[PianoRollNote], viewport: &PianoRollViewport) -> Vec<NoteRect> {
    if !viewport.is_valid() {
        return Vec::new();
    }
    let tick_span = (viewport.max_tick - viewport.min_tick) as f64;
    let rows = (viewport.max_pitch as i32 - viewport.min_pitch as i32 + 1).max(1) as f64;
    let row_height = viewport.height / rows;
    let mut out = Vec::new();
    for note in notes {
        if note.pitch < viewport.min_pitch || note.pitch > viewport.max_pitch {
            continue;
        }
        let start = note.start_tick.get().max(viewport.min_tick);
        let end = note.end_tick().get().min(viewport.max_tick);
        if end <= start {
            continue;
        }
        let x = (start - viewport.min_tick) as f64 / tick_span * viewport.width;
        let width = (end - start) as f64 / tick_span * viewport.width;
        let row_from_top = (viewport.max_pitch as i32 - note.pitch as i32) as f64;
        let y = row_from_top * row_height;
        out.push(NoteRect {
            id: note.id,
            x,
            y,
            width,
            height: row_height,
            pitch: note.pitch,
        });
    }
    out
}
