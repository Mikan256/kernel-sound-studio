//! 純 Rust ヘッドレス譜面レイアウト。
//!
//! 入力は [`Score`] と [`LayoutOptions`] のみ。GPUI やフォントファイルには依存せず、
//! SMuFL/Bravura の計測表（[`crate::smuel`]）から決定論的にグリフ配置・符幹・ビーム・
//! 付点・臨時記号・加線・休符・タイ／スラー・強弱／テキスト・水平スペーシング・
//! 段／ページ組みを求める。出力はページ／段／小節／グリフ／線分／曲線／テキストの
//! 純データで、GPUI 層はこれを描くだけになる（ADR-0004）。

use std::collections::BTreeMap;

use kss_core::{PPQ, TempoMap, TimeSignature};
use kss_score_model::{
    Clef, DirectionKind, KeySignature, Lyric, MeasureId, NoteType, Part, PartId, Score,
    ScoreElementKind, ScoreNote, ScoreNoteId, SlurKind, Stem, Step,
};

use crate::engrave::{
    ClefResolver, accidental_glyph, auto_stem_direction, beam_level, effective_accidental,
    key_signature_steps, plan_auto_beams, staff_y_spaces,
};
use crate::smuel::{
    BRAVURA_FONT_NAME, BRAVURA_GLYPHS, BRAVURA_METRICS_VERSION, BRAVURA_OFL_NOTICE,
    STAFF_SPACES_PER_EM, cp, dynamic_glyph, glyph_metrics, notehead_glyph, rest_glyph,
    time_sig_digit_glyph,
};

/// レイアウト設定。単位は論理ピクセル（staff_space = 1 staff 分の高さ）。
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutOptions {
    pub page_width: f64,
    pub page_height: f64,
    pub margin_left: f64,
    pub margin_right: f64,
    pub margin_top: f64,
    pub margin_bottom: f64,
    /// 1 staff space のピクセル数。
    pub staff_space: f64,
    /// 複数スタッフ間の距離（staff spaces）。
    pub staff_gap_spaces: f64,
    /// パート間の追加距離（staff spaces）。複数パートのときだけ使う。
    pub part_gap_spaces: f64,
    /// マルチパートでパート名を置く左余白（staff spaces）。
    pub part_label_space_spaces: f64,
    /// 段間の追加余白（staff spaces）。
    pub system_gap_spaces: f64,
    /// 小節内左右の余白（staff spaces）。
    pub measure_padding_spaces: f64,
    /// タイトル領域（staff spaces、1ページ目のみ）。
    pub title_space_spaces: f64,
    /// 1 段あたりの最大小節数（None は幅で自動改行のみ）。
    pub max_measures_per_system: Option<usize>,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        Self {
            page_width: 900.0,
            page_height: 1200.0,
            margin_left: 56.0,
            margin_right: 48.0,
            margin_top: 56.0,
            margin_bottom: 56.0,
            staff_space: 8.0,
            staff_gap_spaces: 6.0,
            part_gap_spaces: 4.0,
            part_label_space_spaces: 8.0,
            system_gap_spaces: 8.0,
            measure_padding_spaces: 1.0,
            title_space_spaces: 4.0,
            max_measures_per_system: None,
        }
    }
}

/// グリフの役割。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GlyphRole {
    Clef,
    KeySignature,
    TimeSignature,
    Notehead,
    Rest,
    Dot,
    Accidental,
    Flag,
    Articulation,
    Dynamic,
}

/// 配置済みグリフ（Bravura の SMuFL コードポイント + ベースライン原点）。
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedGlyph {
    pub page: usize,
    pub system: usize,
    pub measure: Option<MeasureId>,
    pub staff: u32,
    pub note_id: Option<ScoreNoteId>,
    pub role: GlyphRole,
    pub code: char,
    pub name: &'static str,
    /// グリフ原点（左端・ベースライン）のページ座標（px）。
    pub x: f64,
    pub y: f64,
    /// このグリフの 1 em のピクセル数（Bravura は 1 em = 4 staff spaces）。
    pub em_px: f64,
    /// 送り幅（px）。
    pub advance_px: f64,
}

/// 線分の役割。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LineKind {
    Staff,
    Barline,
    Ledger,
    Stem,
    Beam,
    /// パートを束ねるシステム左端の括弧（縦線・上下の爪）。
    Bracket,
    /// 複数スタッフのパートを束ねる中括弧（縦線で表現）。
    Brace,
}

/// ページ座標上の線分。
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedLine {
    pub page: usize,
    pub system: usize,
    pub measure: Option<MeasureId>,
    pub note_id: Option<ScoreNoteId>,
    pub kind: LineKind,
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    pub thickness: f64,
}

/// 曲線の役割。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CurveKind {
    Tie,
    Slur,
}

/// 配置済み曲線（タイ／スラーの端点。GPUI 側でベジェ曲線にする）。
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedCurve {
    pub page: usize,
    pub system: usize,
    pub kind: CurveKind,
    pub from_note: ScoreNoteId,
    pub to_note: ScoreNoteId,
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    pub thickness: f64,
}

/// テキストの役割。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextRole {
    Title,
    MeasureNumber,
    Lyric,
    DynamicText,
    Tempo,
    Words,
    Rehearsal,
    PartName,
    PartAbbreviation,
}

/// 配置済みテキスト（歌詞・テンポ・強弱フォールバック・小節番号など）。
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedText {
    pub page: usize,
    pub system: usize,
    pub measure: Option<MeasureId>,
    pub note_id: Option<ScoreNoteId>,
    pub role: TextRole,
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub size_px: f64,
}

/// 音符／休符の配置アンカー（再生カーソルやテスト用）。
#[derive(Debug, Clone, PartialEq)]
pub struct NoteLayout {
    pub note_id: ScoreNoteId,
    pub measure_id: MeasureId,
    pub measure_index: u32,
    pub page: usize,
    pub system: usize,
    pub staff: u32,
    pub voice: u32,
    /// 符頭中心のページ座標。
    pub x: f64,
    pub y: f64,
    /// 絶対ティック。
    pub tick_start: i64,
    pub tick_end: i64,
    pub is_rest: bool,
}

/// 小節の配置。
#[derive(Debug, Clone, PartialEq)]
pub struct MeasureLayout {
    pub id: MeasureId,
    /// この小節が属するパート。
    pub part_id: PartId,
    pub index: u32,
    pub page: usize,
    pub system: usize,
    pub x: f64,
    pub width: f64,
    /// 属性ブロックの後の譜面コンテンツ開始 x。
    pub content_x: f64,
    /// 小節の開始／終了ティック（絶対）。
    pub tick_start: i64,
    pub tick_end: i64,
    /// このパート内スタッフの最上線 y。
    pub staff_tops: Vec<f64>,
}

/// 段内の 1 パート分の縦配置情報。
#[derive(Debug, Clone, PartialEq)]
pub struct SystemPartLayout {
    pub part_id: PartId,
    pub name: String,
    pub abbreviation: Option<String>,
    pub staff_count: u32,
    /// このパートのスタッフ番号（1 始まり）ごとの最上線 y。
    pub staff_tops: Vec<f64>,
    /// システム括弧に含まれるか（マルチパート時 true）。
    pub bracket: bool,
    /// 複数スタッフを中括弧で束ねるか（マルチパート時 true）。
    pub brace: bool,
}

/// ページ。
#[derive(Debug, Clone, PartialEq)]
pub struct PageLayout {
    pub index: usize,
    pub width: f64,
    pub height: f64,
    pub system_indices: Vec<usize>,
}

/// 段（システム）。
#[derive(Debug, Clone, PartialEq)]
pub struct SystemLayout {
    pub index: usize,
    pub page: usize,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub measure_indices: Vec<u32>,
    /// スタッフ番号（パート順・パート内 1 始まり）ごとの最上線 y。
    pub staff_tops: Vec<f64>,
    /// パートごとの縦配置・名前・括弧情報（パート順）。
    pub parts: Vec<SystemPartLayout>,
}

/// 再生カーソル位置。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutCursor {
    pub page: usize,
    pub system: usize,
    pub measure_index: Option<u32>,
    pub x: f64,
    pub y: f64,
    pub tick: i64,
}

/// レイアウト結果一式。
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutResult {
    pub options: LayoutOptions,
    pub pages: Vec<PageLayout>,
    pub systems: Vec<SystemLayout>,
    pub measures: Vec<MeasureLayout>,
    pub glyphs: Vec<PlacedGlyph>,
    pub lines: Vec<PlacedLine>,
    pub curves: Vec<PlacedCurve>,
    pub texts: Vec<PlacedText>,
    pub notes: Vec<NoteLayout>,
}

impl LayoutResult {
    /// 指定ティックの再生カーソル位置。末尾を超えたら最終段の終端へクランプ。
    pub fn cursor_at_tick(&self, tick: i64) -> LayoutCursor {
        if self.measures.is_empty() {
            return LayoutCursor {
                page: 0,
                system: 0,
                measure_index: None,
                x: self.options.margin_left,
                y: self.options.margin_top,
                tick: tick.max(0),
            };
        }
        let t = tick.max(0);
        let mut chosen = &self.measures[0];
        for m in &self.measures {
            if t >= m.tick_start && t < m.tick_end {
                chosen = m;
                break;
            }
            if t >= m.tick_end {
                chosen = m;
            }
        }
        let span = (chosen.tick_end - chosen.tick_start).max(1);
        let frac = ((t - chosen.tick_start).clamp(0, span)) as f64 / span as f64;
        let x = chosen.content_x + (chosen.x + chosen.width - chosen.content_x) * frac;
        let system = self
            .systems
            .get(chosen.system)
            .cloned()
            .unwrap_or(SystemLayout {
                index: 0,
                page: 0,
                y: self.options.margin_top,
                width: self.options.page_width,
                height: 0.0,
                measure_indices: Vec::new(),
                staff_tops: vec![self.options.margin_top],
                parts: Vec::new(),
            });
        let top = system.staff_tops.first().copied().unwrap_or(system.y);
        LayoutCursor {
            page: chosen.page,
            system: chosen.system,
            measure_index: Some(chosen.index),
            x,
            y: top + 2.0 * self.options.staff_space,
            tick: t,
        }
    }

    /// サンプル位置から再生カーソルを求める（テンポマップでティックへ変換）。
    pub fn cursor_at_sample(&self, sample: i64, tempo: &TempoMap) -> LayoutCursor {
        let tick = tempo.samples_to_ticks(kss_core::SamplePos(sample)).get();
        self.cursor_at_tick(tick)
    }

    /// 指定役割のグリフ。
    pub fn glyphs_of(&self, role: GlyphRole) -> Vec<&PlacedGlyph> {
        self.glyphs.iter().filter(|g| g.role == role).collect()
    }

    /// 指定種類の線分。
    pub fn lines_of(&self, kind: LineKind) -> Vec<&PlacedLine> {
        self.lines.iter().filter(|l| l.kind == kind).collect()
    }

    /// 指定役割のテキスト。
    pub fn texts_of(&self, role: TextRole) -> Vec<&PlacedText> {
        self.texts.iter().filter(|t| t.role == role).collect()
    }

    /// 決定論的ゴールデンスナップショット（座標は 1/100 px に丸める）。
    pub fn snapshot(&self) -> String {
        let mut s = String::new();
        let r = |v: f64| format!("{:.2}", v + 0.0);
        s.push_str(&format!(
            "layout version={} font={} spaces_per_em={}\n",
            BRAVURA_METRICS_VERSION, BRAVURA_FONT_NAME, STAFF_SPACES_PER_EM
        ));
        s.push_str(&format!("license={}\n", BRAVURA_OFL_NOTICE));
        s.push_str(&format!("glyph_table={}\n", BRAVURA_GLYPHS.len()));
        s.push_str(&format!(
            "options page={}x{} margin={},{},{},{} staff_space={} gap={} system_gap={}\n",
            r(self.options.page_width),
            r(self.options.page_height),
            r(self.options.margin_left),
            r(self.options.margin_top),
            r(self.options.margin_right),
            r(self.options.margin_bottom),
            r(self.options.staff_space),
            r(self.options.staff_gap_spaces),
            r(self.options.system_gap_spaces)
        ));
        // 単一パートの既存ゴールデンを変えないため、パート情報は
        // 複数パートのレイアウトでだけ出力する。
        let multi_part = {
            let mut parts: Vec<PartId> = self.measures.iter().map(|m| m.part_id).collect();
            parts.sort_unstable();
            parts.dedup();
            parts.len() > 1
        };
        for p in &self.pages {
            s.push_str(&format!(
                "page {} {}x{} systems={:?}\n",
                p.index,
                r(p.width),
                r(p.height),
                p.system_indices
            ));
        }
        for sy in &self.systems {
            s.push_str(&format!(
                "system {} page={} y={} w={} h={} measures={:?} staff_tops={:?}\n",
                sy.index,
                sy.page,
                r(sy.y),
                r(sy.width),
                r(sy.height),
                sy.measure_indices,
                sy.staff_tops.iter().map(|v| r(*v)).collect::<Vec<_>>()
            ));
            if multi_part {
                for sp in &sy.parts {
                    s.push_str(&format!(
                        "system_part system={} part={} name={:?} abbr={:?} staves={} bracket={} brace={} staff_tops={:?}\n",
                        sy.index,
                        sp.part_id.as_u64(),
                        sp.name,
                        sp.abbreviation,
                        sp.staff_count,
                        sp.bracket,
                        sp.brace,
                        sp.staff_tops.iter().map(|v| r(*v)).collect::<Vec<_>>()
                    ));
                }
            }
        }
        for m in &self.measures {
            if multi_part {
                s.push_str(&format!(
                    "measure id={} part={} idx={} page={} system={} x={} w={} content_x={} ticks={}..{}\n",
                    m.id.as_u64(),
                    m.part_id.as_u64(),
                    m.index,
                    m.page,
                    m.system,
                    r(m.x),
                    r(m.width),
                    r(m.content_x),
                    m.tick_start,
                    m.tick_end
                ));
            } else {
                s.push_str(&format!(
                    "measure id={} idx={} page={} system={} x={} w={} content_x={} ticks={}..{}\n",
                    m.id.as_u64(),
                    m.index,
                    m.page,
                    m.system,
                    r(m.x),
                    r(m.width),
                    r(m.content_x),
                    m.tick_start,
                    m.tick_end
                ));
            }
        }
        for g in &self.glyphs {
            s.push_str(&format!(
                "glyph page={} system={} measure={:?} staff={} note={:?} role={:?} code=U+{:04X} name={} x={} y={} em={}\n",
                g.page,
                g.system,
                g.measure.map(|m| m.as_u64()),
                g.staff,
                g.note_id.map(|n| n.as_u64()),
                g.role,
                g.code as u32,
                g.name,
                r(g.x),
                r(g.y),
                r(g.em_px)
            ));
        }
        for l in &self.lines {
            s.push_str(&format!(
                "line page={} system={} measure={:?} note={:?} kind={:?} ({},{})-({},{}) t={}\n",
                l.page,
                l.system,
                l.measure.map(|m| m.as_u64()),
                l.note_id.map(|n| n.as_u64()),
                l.kind,
                r(l.x1),
                r(l.y1),
                r(l.x2),
                r(l.y2),
                r(l.thickness)
            ));
        }
        for c in &self.curves {
            s.push_str(&format!(
                "curve page={} system={} kind={:?} from={} to={} ({},{})-({},{}) t={}\n",
                c.page,
                c.system,
                c.kind,
                c.from_note.as_u64(),
                c.to_note.as_u64(),
                r(c.x1),
                r(c.y1),
                r(c.x2),
                r(c.y2),
                r(c.thickness)
            ));
        }
        for t in &self.texts {
            s.push_str(&format!(
                "text page={} system={} measure={:?} note={:?} role={:?} x={} y={} size={} text={:?}\n",
                t.page,
                t.system,
                t.measure.map(|m| m.as_u64()),
                t.note_id.map(|n| n.as_u64()),
                t.role,
                r(t.x),
                r(t.y),
                r(t.size_px),
                t.text
            ));
        }
        for n in &self.notes {
            s.push_str(&format!(
                "note id={} measure={} idx={} page={} system={} staff={} voice={} x={} y={} ticks={}..{} rest={}\n",
                n.note_id.as_u64(),
                n.measure_id.as_u64(),
                n.measure_index,
                n.page,
                n.system,
                n.staff,
                n.voice,
                r(n.x),
                r(n.y),
                n.tick_start,
                n.tick_end,
                n.is_rest
            ));
        }
        s
    }
}

#[derive(Debug, Clone)]
struct CoreNote {
    note_id: ScoreNoteId,
    staff: u32,
    voice: u32,
    offset: i64,
    duration: i64,
    is_chord: bool,
    is_rest: bool,
    kind: ScoreElementKind,
    note_type: Option<NoteType>,
    dots: u8,
    tie_start: bool,
    tie_stop: bool,
    slurs: Vec<kss_score_model::SlurMark>,
    articulations: Vec<kss_score_model::Articulation>,
    lyrics: Vec<Lyric>,
    stem: Option<Stem>,
    beams: Vec<kss_score_model::BeamMark>,
}

impl CoreNote {
    fn from_score(n: &ScoreNote) -> Self {
        Self {
            note_id: n.id(),
            staff: n.staff(),
            voice: n.voice(),
            offset: n.offset_ticks(),
            duration: n.duration_ticks(),
            is_chord: n.is_chord_tone(),
            is_rest: n.is_rest(),
            kind: n.kind(),
            note_type: n.note_type(),
            dots: n.dots(),
            tie_start: n.tie_start(),
            tie_stop: n.tie_stop(),
            slurs: n.slurs().to_vec(),
            articulations: n.articulations().to_vec(),
            lyrics: n.lyrics().to_vec(),
            stem: n.stem(),
            beams: n.beams().to_vec(),
        }
    }
    /// ScoreNote 互換の参照を作るための一時ラッパではなく、自動規則に必要な値を直接使う。
    fn pseudo(&self) -> ScoreNote {
        let kind = self.kind;
        // 自動規則関数は ScoreNote の getter を使うため、構築済みの値を渡す。
        // 検証済みの値なのでここで失敗しない。
        ScoreNote::new(
            self.note_id,
            kss_score_model::ScoreNoteInit {
                measure_id: Some(MeasureId(0)),
                staff: self.staff,
                voice: self.voice,
                offset_ticks: self.offset,
                duration_ticks: self.duration,
                is_chord_tone: self.is_chord,
                kind: Some(kind),
                note_type: self.note_type,
                dots: self.dots,
                tie_start: self.tie_start,
                tie_stop: self.tie_stop,
                beams: self.beams.clone(),
                slurs: self.slurs.clone(),
                articulations: self.articulations.clone(),
                lyrics: self.lyrics.clone(),
                stem: self.stem,
                ..Default::default()
            },
        )
        .expect("core note validated from model")
    }
}

#[derive(Debug, Clone)]
struct CoreMeasure {
    measure_id: MeasureId,
    measure_index: u32,
    number: String,
    tick_start: i64,
    tick_end: i64,
    time: TimeSignature,
    clefs: BTreeMap<u32, Clef>,
    key_fifths: BTreeMap<u32, i32>,
    notes: Vec<CoreNote>,
    directions: Vec<kss_score_model::Direction>,
    rel_x: BTreeMap<i64, f64>,
    content_width: f64,
    attr_width: f64,
}

fn min_space_spaces(note_type: Option<NoteType>, is_rest: bool, dots: u8) -> f64 {
    let base = match note_type {
        Some(NoteType::Long | NoteType::Breve | NoteType::Whole) => 4.0,
        Some(NoteType::Half) => 3.0,
        Some(NoteType::Quarter) => 2.4,
        Some(NoteType::Eighth) => 1.8,
        Some(NoteType::Sixteenth) => 1.45,
        Some(NoteType::ThirtySecond) => 1.25,
        _ => 1.15,
    };
    base + dots as f64 * 0.35 + if is_rest { 0.2 } else { 0.0 }
}

fn attr_block_width(core: &CoreMeasure, options: &LayoutOptions) -> f64 {
    let sp = options.staff_space;
    let mut clef_w: f64 = 0.0;
    for clef in core.clefs.values() {
        let code = match clef.sign.as_str() {
            "F" => cp::F_CLEF,
            "C" => cp::C_CLEF,
            _ => cp::G_CLEF,
        };
        if let Some(g) = glyph_metrics(code) {
            clef_w = clef_w.max(g.advance * sp);
        }
    }
    let mut key_count = 0usize;
    for fifths in core.key_fifths.values() {
        key_count = key_count.max(fifths.abs().min(7) as usize);
    }
    let key_w = if key_count > 0 {
        key_count as f64 * 0.78 * sp + 0.35 * sp
    } else {
        0.0
    };
    let time_w = 1.55 * sp;
    let mut w = clef_w + 0.45 * sp + key_w + time_w + 0.45 * sp;
    if key_count == 0 {
        w -= 0.35 * sp + 0.35 * sp;
    }
    w.max(1.0 * sp)
}

fn build_part_core_measures(
    score: &Score,
    part: &Part,
    options: &LayoutOptions,
    start_map: &BTreeMap<u32, i64>,
) -> BTreeMap<u32, CoreMeasure> {
    let part_id = part.id();
    let staves = part.staff_count().max(1);
    let measures = score.measures_of_part(part_id);
    let sp = options.staff_space;
    let mut clef_resolver = ClefResolver::new(staves);
    let mut cores = BTreeMap::new();
    for m in measures {
        for a in score.attributes_in_measure(m.id()) {
            clef_resolver.apply(a);
        }
        let idx = m.index();
        let tick_start = *start_map.get(&idx).unwrap_or(&0);
        let dur = score.measure_duration_ticks(idx).max(PPQ / 16);
        let tick_end = tick_start + dur;
        let time = score.time_signature_at_index(idx).unwrap_or_default();
        let mut clefs = BTreeMap::new();
        let mut key_fifths = BTreeMap::new();
        for staff in 1..=staves {
            clefs.insert(staff, clef_resolver.get(staff).clone());
            let key = score
                .key_signature_at_index(idx, staff)
                .unwrap_or(KeySignature {
                    fifths: 0,
                    mode: None,
                });
            key_fifths.insert(staff, key.fifths);
        }
        let raw_notes = score.notes_in_measure(m.id());
        let notes: Vec<CoreNote> = raw_notes.iter().map(|n| CoreNote::from_score(n)).collect();
        let directions: Vec<kss_score_model::Direction> = score
            .directions_in_measure(m.id())
            .into_iter()
            .cloned()
            .collect();

        // 水平スペーシング: 同一 offset の和音は同じ x に置く。
        let mut offsets: Vec<i64> = notes
            .iter()
            .filter(|n| !n.is_chord)
            .map(|n| n.offset)
            .collect();
        offsets.sort_unstable();
        offsets.dedup();
        if offsets.is_empty() {
            offsets.extend(notes.iter().map(|n| n.offset));
        }
        let padding = options.measure_padding_spaces * sp;
        let mut cursor = padding;
        let mut rel_x = BTreeMap::new();
        for off in offsets {
            let mut max_w: f64 = 1.6 * sp;
            let mut has_acc = false;
            let mut max_dots = 0u8;
            for n in notes.iter().filter(|n| n.offset == off) {
                let w = min_space_spaces(n.note_type, n.is_rest, n.dots) * sp;
                max_w = max_w.max(w);
                max_dots = max_dots.max(n.dots);
                if let ScoreElementKind::Note {
                    step,
                    alter_centi,
                    accidental,
                    ..
                } = n.kind
                {
                    let fifths = *key_fifths.get(&n.staff).unwrap_or(&0);
                    if effective_accidental(fifths, step, alter_centi, accidental).is_some() {
                        has_acc = true;
                    }
                }
            }
            if has_acc {
                max_w += 1.05 * sp;
            }
            if max_dots > 0 {
                max_w += max_dots as f64 * 0.42 * sp;
            }
            let center = cursor + max_w * 0.5;
            rel_x.insert(off, center);
            cursor += max_w;
        }
        let content_width = cursor + padding;
        let mut core = CoreMeasure {
            measure_id: m.id(),
            measure_index: idx,
            number: m.number().to_string(),
            tick_start,
            tick_end,
            time,
            clefs,
            key_fifths,
            notes,
            directions,
            rel_x,
            content_width,
            attr_width: 0.0,
        };
        core.attr_width = attr_block_width(&core, options);
        cores.insert(idx, core);
    }
    cores
}

struct CoreGroupMeasure {
    index: u32,
    content_width: f64,
    attr_width: f64,
    /// (パート順インデックス, そのパートの小節コア)。
    cores: Vec<(usize, CoreMeasure)>,
}

fn build_core_groups(
    score: &Score,
    parts: &[Part],
    options: &LayoutOptions,
) -> Vec<CoreGroupMeasure> {
    let start_map: BTreeMap<u32, i64> = score.measure_start_ticks().into_iter().collect();
    let mut maps: Vec<BTreeMap<u32, CoreMeasure>> = parts
        .iter()
        .map(|p| build_part_core_measures(score, p, options, &start_map))
        .collect();
    let indices = score.measure_indices();
    let mut groups = Vec::new();
    for idx in indices {
        let mut cores = Vec::new();
        for (pi, map) in maps.iter_mut().enumerate() {
            if let Some(core) = map.remove(&idx) {
                cores.push((pi, core));
            }
        }
        if cores.is_empty() {
            continue;
        }
        let content_width = cores
            .iter()
            .map(|(_, c)| c.content_width)
            .fold(0.0_f64, f64::max);
        let attr_width = cores
            .iter()
            .map(|(_, c)| c.attr_width)
            .fold(0.0_f64, f64::max);
        groups.push(CoreGroupMeasure {
            index: idx,
            content_width,
            attr_width,
            cores,
        });
    }
    groups
}

/// 段内の全パートのスタッフ縦位置を求める。
/// 返値: (パート別配置, 全スタッフを連結した最上線 y, システムの譜面高さ)。
fn build_system_parts(
    system_y: f64,
    parts: &[Part],
    options: &LayoutOptions,
) -> (Vec<SystemPartLayout>, Vec<f64>, f64) {
    let sp = options.staff_space;
    let multi_part = parts.len() > 1;
    let mut y = system_y;
    let mut part_layouts = Vec::new();
    let mut all_tops = Vec::new();
    let mut last_bottom = system_y + 4.0 * sp;
    for (pi, part) in parts.iter().enumerate() {
        if pi > 0 {
            y += options.part_gap_spaces * sp;
        }
        let staves = part.staff_count().max(1) as usize;
        let start = y;
        let local: Vec<f64> = (0..staves)
            .map(|s| start + s as f64 * (4.0 + options.staff_gap_spaces) * sp)
            .collect();
        let bottom = *local.last().unwrap_or(&start) + 4.0 * sp;
        all_tops.extend(local.iter().copied());
        part_layouts.push(SystemPartLayout {
            part_id: part.id(),
            name: part.name().to_string(),
            abbreviation: part.abbreviation().map(str::to_string),
            staff_count: staves as u32,
            staff_tops: local,
            bracket: multi_part,
            brace: multi_part && staves > 1,
        });
        last_bottom = bottom;
        y = bottom + options.staff_gap_spaces * sp;
    }
    if parts.is_empty() {
        all_tops.push(system_y);
        last_bottom = system_y + 4.0 * sp;
    }
    (part_layouts, all_tops, last_bottom - system_y)
}

/// 譜面全体をレイアウトする。
pub fn layout_score(score: &Score, options: &LayoutOptions) -> LayoutResult {
    let sp = options.staff_space;
    let parts: Vec<Part> = score.parts().cloned().collect();
    let multi_part = parts.len() > 1;
    let groups = build_core_groups(score, &parts, options);
    let label_space = if multi_part {
        options.part_label_space_spaces * sp
    } else {
        0.0
    };
    let system_content_x = options.margin_left + label_space;
    let content_width = (options.page_width - system_content_x - options.margin_right).max(sp);
    let (_, _, system_staff_height) = build_system_parts(0.0, &parts, options);
    let system_height = system_staff_height + options.system_gap_spaces * sp;
    let page_content_height =
        (options.page_height - options.margin_top - options.margin_bottom).max(sp);
    let title_space = if score.title().is_empty() {
        0.0
    } else {
        options.title_space_spaces * sp
    };

    // 第1パス: 幅に基づいて小節を段へ分割する（ページは第2パスで決める）。
    let mut systems_measures: Vec<Vec<usize>> = Vec::new();
    let mut current_system: Vec<usize> = Vec::new();
    let mut current_x = 0.0f64;
    for (ci, group) in groups.iter().enumerate() {
        let first_in_system = current_system.is_empty();
        let width = group.content_width
            + if first_in_system {
                group.attr_width
            } else {
                0.0
            };
        let force_break = options
            .max_measures_per_system
            .is_some_and(|max| current_system.len() >= max);
        if !current_system.is_empty() && (current_x + width > content_width + 1e-6 || force_break) {
            systems_measures.push(std::mem::take(&mut current_system));
            current_x = 0.0;
        }
        let first_now = current_system.is_empty();
        let w = group.content_width + if first_now { group.attr_width } else { 0.0 };
        current_system.push(ci);
        current_x += w;
    }
    if !current_system.is_empty() {
        systems_measures.push(current_system);
    }

    // 第2パス: 実配置。
    let mut result = LayoutResult {
        options: options.clone(),
        pages: Vec::new(),
        systems: Vec::new(),
        measures: Vec::new(),
        glyphs: Vec::new(),
        lines: Vec::new(),
        curves: Vec::new(),
        texts: Vec::new(),
        notes: Vec::new(),
    };

    let run_count = systems_measures.len();
    result.pages.push(PageLayout {
        index: 0,
        width: options.page_width,
        height: options.page_height,
        system_indices: Vec::new(),
    });
    if run_count == 0 {
        return result;
    }

    let mut used_height = title_space;
    let mut current_page = 0usize;
    for (si, measure_cis) in systems_measures.iter().enumerate() {
        // ページ判定: 現在ページの残り高さを確認し、溢れる場合は次ページへ。
        if si > 0 && used_height + system_height > page_content_height + 1e-6 {
            current_page += 1;
            used_height = 0.0;
            result.pages.push(PageLayout {
                index: current_page,
                width: options.page_width,
                height: options.page_height,
                system_indices: Vec::new(),
            });
        }
        let page = current_page;
        let system_y = options.margin_top + used_height;
        used_height += system_height;
        let (sys_parts, staff_tops, _) = build_system_parts(system_y, &parts, options);
        let mut sys_measure_indices = Vec::new();
        let mut sys_x = system_content_x;
        let sys_index = result.systems.len();

        for (pos, &ci) in measure_cis.iter().enumerate() {
            let group = &groups[ci];
            let first_in_system = pos == 0;
            let attr_w = if first_in_system {
                group.attr_width
            } else {
                0.0
            };
            let measure_x = sys_x;
            let width = attr_w + group.content_width;
            let content_x = measure_x + attr_w;
            let mut number_written = false;

            for (pi, core) in &group.cores {
                let part_layout = &sys_parts[*pi];
                let staff_y: Vec<f64> = part_layout.staff_tops.clone();
                let staves = staff_y.len().max(1);
                let bar_top = staff_y[0];
                let bar_bottom = staff_y[staff_y.len().saturating_sub(1)] + 4.0 * sp;

                // 小節レコード（パートごと）。
                result.measures.push(MeasureLayout {
                    id: core.measure_id,
                    part_id: part_layout.part_id,
                    index: core.measure_index,
                    page,
                    system: sys_index,
                    x: measure_x,
                    width,
                    content_x,
                    tick_start: core.tick_start,
                    tick_end: core.tick_end,
                    staff_tops: staff_y.clone(),
                });

                // 小節番号はパート群で 1 回だけ（最上パートの上に置く）。
                if !number_written {
                    number_written = true;
                    result.texts.push(PlacedText {
                        page,
                        system: sys_index,
                        measure: Some(core.measure_id),
                        note_id: None,
                        role: TextRole::MeasureNumber,
                        text: core.number.clone(),
                        x: measure_x + 0.2 * sp,
                        y: staff_y[0] - 1.6 * sp,
                        size_px: 0.95 * sp,
                    });
                }

                // スタッフ線・小節線。
                for top in &staff_y {
                    for line in 0..5 {
                        let y = top + line as f64 * sp;
                        result.lines.push(PlacedLine {
                            page,
                            system: sys_index,
                            measure: Some(core.measure_id),
                            note_id: None,
                            kind: LineKind::Staff,
                            x1: measure_x,
                            y1: y,
                            x2: measure_x + width,
                            y2: y,
                            thickness: 0.12 * sp,
                        });
                    }
                }
                result.lines.push(PlacedLine {
                    page,
                    system: sys_index,
                    measure: Some(core.measure_id),
                    note_id: None,
                    kind: LineKind::Barline,
                    x1: measure_x + width,
                    y1: bar_top,
                    x2: measure_x + width,
                    y2: bar_bottom,
                    thickness: 0.18 * sp,
                });
                // 段頭の左小節線（パートごと）。
                if first_in_system {
                    result.lines.push(PlacedLine {
                        page,
                        system: sys_index,
                        measure: Some(core.measure_id),
                        note_id: None,
                        kind: LineKind::Barline,
                        x1: measure_x,
                        y1: bar_top,
                        x2: measure_x,
                        y2: bar_bottom,
                        thickness: 0.12 * sp,
                    });
                }

                // 属性（クレフ・調号・拍子）を段頭に置く。
                if first_in_system {
                    render_attributes(
                        &mut result,
                        core,
                        page,
                        sys_index,
                        measure_x,
                        &staff_y,
                        options,
                    );
                }

                // 小節内の音符を描く。
                render_measure_notes(
                    &mut result,
                    core,
                    page,
                    sys_index,
                    content_x,
                    &staff_y,
                    options,
                );
                let _ = staves;
            }
            sys_measure_indices.push(group.index);
            sys_x += width;
        }

        // マルチパート: システム括弧・複数スタッフの中括弧・パート名を置く。
        if multi_part {
            let bracket_x = system_content_x - 0.9 * sp;
            let top = sys_parts
                .first()
                .and_then(|p| p.staff_tops.first())
                .copied()
                .unwrap_or(system_y);
            let bottom = sys_parts
                .last()
                .and_then(|p| p.staff_tops.last())
                .map(|t| t + 4.0 * sp)
                .unwrap_or(system_y + 4.0 * sp);
            result.lines.push(PlacedLine {
                page,
                system: sys_index,
                measure: None,
                note_id: None,
                kind: LineKind::Bracket,
                x1: bracket_x,
                y1: top,
                x2: bracket_x,
                y2: bottom,
                thickness: 0.22 * sp,
            });
            for cap_y in [top, bottom] {
                result.lines.push(PlacedLine {
                    page,
                    system: sys_index,
                    measure: None,
                    note_id: None,
                    kind: LineKind::Bracket,
                    x1: bracket_x,
                    y1: cap_y,
                    x2: bracket_x + 0.65 * sp,
                    y2: cap_y,
                    thickness: 0.22 * sp,
                });
            }
            for sp_layout in &sys_parts {
                if sp_layout.brace && sp_layout.staff_tops.len() > 1 {
                    let bx = system_content_x - 0.35 * sp;
                    let b_top = sp_layout.staff_tops[0];
                    let b_bottom = sp_layout.staff_tops[sp_layout.staff_tops.len() - 1] + 4.0 * sp;
                    result.lines.push(PlacedLine {
                        page,
                        system: sys_index,
                        measure: None,
                        note_id: None,
                        kind: LineKind::Brace,
                        x1: bx,
                        y1: b_top,
                        x2: bx,
                        y2: b_bottom,
                        thickness: 0.28 * sp,
                    });
                }
                let (label, role) = if si == 0 || sp_layout.abbreviation.is_none() {
                    (sp_layout.name.clone(), TextRole::PartName)
                } else {
                    (
                        sp_layout.abbreviation.clone().unwrap_or_default(),
                        TextRole::PartAbbreviation,
                    )
                };
                if !label.is_empty() {
                    result.texts.push(PlacedText {
                        page,
                        system: sys_index,
                        measure: None,
                        note_id: None,
                        role,
                        text: label,
                        x: options.margin_left,
                        y: sp_layout.staff_tops.first().copied().unwrap_or(system_y) + 2.0 * sp,
                        size_px: 1.1 * sp,
                    });
                }
            }
        }

        let system = SystemLayout {
            index: sys_index,
            page,
            y: system_y,
            width: sys_x - options.margin_left,
            height: system_staff_height,
            measure_indices: sys_measure_indices,
            staff_tops: staff_tops.clone(),
            parts: sys_parts,
        };
        result.systems.push(system);
        result.pages[page].system_indices.push(sys_index);
    }

    // タイトル。
    if !score.title().is_empty() {
        result.texts.push(PlacedText {
            page: 0,
            system: 0,
            measure: None,
            note_id: None,
            role: TextRole::Title,
            text: score.title().to_string(),
            x: options.margin_left,
            y: options.margin_top + 2.4 * sp,
            size_px: 2.0 * sp,
        });
    }

    // タイ・スラーを配置する。
    render_ties_and_slurs(&mut result, score);

    result
}

fn render_attributes(
    result: &mut LayoutResult,
    core: &CoreMeasure,
    page: usize,
    system: usize,
    measure_x: f64,
    staff_tops: &[f64],
    options: &LayoutOptions,
) {
    let sp = options.staff_space;
    // 1 em = STAFF_SPACES_PER_EM staff spaces（SMuFL）。描画側はこの em_px を
    // そのままフォントサイズとして使い、計測表の staff space 単位と整合させる。
    let em = sp * STAFF_SPACES_PER_EM;
    let mut x_cursor = measure_x + 0.25 * sp;

    // クレフ（各スタッフ）。
    let mut max_clef_w: f64 = 0.0;
    for (staff_index, clef) in core.clefs.iter() {
        let code = match clef.sign.as_str() {
            "F" => cp::F_CLEF,
            "C" => cp::C_CLEF,
            _ => cp::G_CLEF,
        };
        let Some(g) = glyph_metrics(code) else {
            continue;
        };
        let top = staff_tops
            .get((*staff_index as usize).saturating_sub(1))
            .copied()
            .unwrap_or(staff_tops[0]);
        // G クレフは基準線（G4）に巻き付くようベースラインを調整する。
        let baseline = if clef.sign == "F" {
            top + 1.9 * sp
        } else if clef.sign == "C" {
            top + 2.4 * sp
        } else {
            top + 2.9 * sp
        };
        result.glyphs.push(PlacedGlyph {
            page,
            system,
            measure: Some(core.measure_id),
            staff: *staff_index,
            note_id: None,
            role: GlyphRole::Clef,
            code,
            name: g.name,
            x: x_cursor,
            y: baseline,
            em_px: em,
            advance_px: g.advance * sp,
        });
        max_clef_w = max_clef_w.max(g.advance * sp);
    }
    x_cursor += max_clef_w + 0.4 * sp;

    // 調号（各スタッフ）。
    let mut max_key_w: f64 = 0.0;
    for (staff_index, fifths) in core.key_fifths.iter() {
        let key = KeySignature {
            fifths: *fifths,
            mode: None,
        };
        let steps = key_signature_steps(&key);
        let top = staff_tops
            .get((*staff_index as usize).saturating_sub(1))
            .copied()
            .unwrap_or(staff_tops[0]);
        let mut kx = x_cursor;
        for (step, acc) in steps {
            let code = accidental_glyph(acc);
            if let Some(g) = glyph_metrics(code) {
                // 簡易な標準配置: 段の上端から交互に少しずらす。
                let y_off = key_accidental_y_spaces(step, *staff_index);
                result.glyphs.push(PlacedGlyph {
                    page,
                    system,
                    measure: Some(core.measure_id),
                    staff: *staff_index,
                    note_id: None,
                    role: GlyphRole::KeySignature,
                    code,
                    name: g.name,
                    x: kx,
                    y: top + y_off * sp,
                    em_px: em,
                    advance_px: g.advance * sp,
                });
                kx += 0.72 * sp;
            }
        }
        max_key_w = max_key_w.max(kx - x_cursor);
    }
    if max_key_w > 0.0 {
        x_cursor += max_key_w + 0.35 * sp;
    }

    // 拍子記号。
    let beats = core.time.beats_per_bar();
    let unit = core.time.beat_unit();
    let top = staff_tops[0];
    let glyph_size_em = em;
    if let Some(beats_g) = digits_glyph_for(beats)
        && let Some(g) = glyph_metrics(beats_g)
    {
        result.glyphs.push(PlacedGlyph {
            page,
            system,
            measure: Some(core.measure_id),
            staff: 1,
            note_id: None,
            role: GlyphRole::TimeSignature,
            code: beats_g,
            name: g.name,
            x: x_cursor,
            y: top + 1.75 * sp,
            em_px: glyph_size_em,
            advance_px: g.advance * sp,
        });
    }
    if let Some(unit_g) = digits_glyph_for(unit)
        && let Some(g) = glyph_metrics(unit_g)
    {
        result.glyphs.push(PlacedGlyph {
            page,
            system,
            measure: Some(core.measure_id),
            staff: 1,
            note_id: None,
            role: GlyphRole::TimeSignature,
            code: unit_g,
            name: g.name,
            x: x_cursor,
            y: top + 3.75 * sp,
            em_px: glyph_size_em,
            advance_px: g.advance * sp,
        });
    }
}

fn digits_glyph_for(n: u32) -> Option<char> {
    let s = n.to_string();
    if s.len() == 1 {
        return time_sig_digit_glyph(s.as_bytes()[0].saturating_sub(b'0') as u32);
    }
    // 2 桁以上は先頭桁のみ（初期範囲は基本拍子）。
    time_sig_digit_glyph(s.as_bytes()[0].saturating_sub(b'0') as u32)
}

fn key_accidental_y_spaces(step: Step, staff: u32) -> f64 {
    // 調号の縦配置（treble/bass の簡易標準位置、staff space 単位）。
    match (staff, step) {
        (1, Step::F) => 0.0,
        (1, Step::C) => 1.5,
        (1, Step::G) => -0.5,
        (1, Step::D) => 1.0,
        (1, Step::A) => 2.5,
        (1, Step::E) => 0.5,
        (1, Step::B) => 2.0,
        (_, Step::B) => 0.0,
        (_, Step::E) => 1.5,
        (_, Step::A) => -0.5,
        (_, Step::D) => 1.0,
        (_, Step::G) => 2.5,
        (_, Step::C) => 0.5,
        (_, Step::F) => 2.0,
    }
}

#[allow(clippy::too_many_arguments)]
fn render_measure_notes(
    result: &mut LayoutResult,
    core: &CoreMeasure,
    page: usize,
    system: usize,
    content_x: f64,
    staff_tops: &[f64],
    options: &LayoutOptions,
) {
    let sp = options.staff_space;
    // 1 em = STAFF_SPACES_PER_EM staff spaces（SMuFL）。描画側はこの em_px を
    // そのままフォントサイズとして使い、計測表の staff space 単位と整合させる。
    let em = sp * STAFF_SPACES_PER_EM;
    let measure_id = core.measure_id;

    // 自動ビーム計画（明示ビームが無いノートにだけ適用）。
    let pseudo_notes: Vec<ScoreNote> = core.notes.iter().map(|n| n.pseudo()).collect();
    let refs: Vec<&ScoreNote> = pseudo_notes.iter().collect();
    let beam_groups = plan_auto_beams(&refs, core.time);
    let mut in_auto_beam = std::collections::BTreeSet::new();
    for g in &beam_groups {
        for idx in &g.note_indices {
            if let Some(n) = core.notes.get(*idx) {
                in_auto_beam.insert(n.note_id);
            }
        }
    }

    let mut stem_tips: BTreeMap<ScoreNoteId, (f64, f64, f64, Stem)> = BTreeMap::new();
    let mut note_anchors: BTreeMap<ScoreNoteId, NoteLayout> = BTreeMap::new();

    // 和音メンバーをまとめる（同一 staff/voice/offset）。
    let mut chord_members: BTreeMap<(u32, u32, i64), Vec<usize>> = BTreeMap::new();
    for (i, n) in core.notes.iter().enumerate() {
        chord_members
            .entry((n.staff, n.voice, n.offset))
            .or_default()
            .push(i);
    }

    for (idx, n) in core.notes.iter().enumerate() {
        let Some(rel_x) = core.rel_x.get(&n.offset).copied() else {
            continue;
        };
        let center_x = content_x + rel_x;
        let staff_idx = (n.staff as usize).saturating_sub(1);
        let staff_top = staff_tops.get(staff_idx).copied().unwrap_or(staff_tops[0]);
        let clef = core.clefs.get(&n.staff).cloned().unwrap_or(Clef {
            sign: "G".into(),
            line: Some(2),
            clef_octave_change: 0,
        });
        let tick_start = core.tick_start + n.offset;
        let tick_end = tick_start + n.duration;

        if n.is_rest {
            let code = rest_glyph(n.note_type);
            let g = glyph_metrics(code).unwrap_or(&BRAVURA_GLYPHS[0]);
            let y = staff_top + 2.0 * sp;
            result.glyphs.push(PlacedGlyph {
                page,
                system,
                measure: Some(measure_id),
                staff: n.staff,
                note_id: Some(n.note_id),
                role: GlyphRole::Rest,
                code,
                name: g.name,
                x: center_x - g.advance * sp * 0.5,
                y,
                em_px: em,
                advance_px: g.advance * sp,
            });
            for d in 0..n.dots {
                if let Some(dot) = glyph_metrics(cp::AUGMENTATION_DOT) {
                    result.glyphs.push(PlacedGlyph {
                        page,
                        system,
                        measure: Some(measure_id),
                        staff: n.staff,
                        note_id: Some(n.note_id),
                        role: GlyphRole::Dot,
                        code: cp::AUGMENTATION_DOT,
                        name: dot.name,
                        x: center_x + (g.advance * 0.5 + 0.15 + 0.4 * d as f64) * sp,
                        y: y - 1.0 * sp,
                        em_px: em,
                        advance_px: dot.advance * sp,
                    });
                }
            }
            let anchor = NoteLayout {
                note_id: n.note_id,
                measure_id,
                measure_index: core.measure_index,
                page,
                system,
                staff: n.staff,
                voice: n.voice,
                x: center_x,
                y,
                tick_start,
                tick_end,
                is_rest: true,
            };
            note_anchors.insert(n.note_id, anchor.clone());
            result.notes.push(anchor);
            continue;
        }

        let ScoreElementKind::Note {
            step,
            alter_centi,
            octave,
            accidental,
        } = n.kind
        else {
            continue;
        };
        let y_sp = staff_y_spaces(&clef, step, octave);
        let y = staff_top + y_sp * sp;
        let code = notehead_glyph(n.note_type);
        let g = glyph_metrics(code).unwrap_or(&BRAVURA_GLYPHS[0]);
        let fifths = *core.key_fifths.get(&n.staff).unwrap_or(&0);

        // 臨時記号。
        if let Some(acc) = effective_accidental(fifths, step, alter_centi, accidental) {
            let acode = accidental_glyph(acc);
            if let Some(ag) = glyph_metrics(acode) {
                let accidental_advance = ag.advance * sp + 0.25 * sp;
                result.glyphs.push(PlacedGlyph {
                    page,
                    system,
                    measure: Some(measure_id),
                    staff: n.staff,
                    note_id: Some(n.note_id),
                    role: GlyphRole::Accidental,
                    code: acode,
                    name: ag.name,
                    x: center_x - g.advance * sp * 0.5 - accidental_advance,
                    y,
                    em_px: em,
                    advance_px: ag.advance * sp,
                });
            }
        }

        // 加線。
        add_ledger_lines(
            result, page, system, measure_id, n.note_id, center_x, staff_top, y_sp, sp,
        );

        // 符頭。
        result.glyphs.push(PlacedGlyph {
            page,
            system,
            measure: Some(measure_id),
            staff: n.staff,
            note_id: Some(n.note_id),
            role: GlyphRole::Notehead,
            code,
            name: g.name,
            x: center_x - g.advance * sp * 0.5,
            y,
            em_px: em,
            advance_px: g.advance * sp,
        });

        // 符幹方向（和音メンバーを考慮）。
        let members = chord_members
            .get(&(n.staff, n.voice, n.offset))
            .cloned()
            .unwrap_or_else(|| vec![idx]);
        let member_refs: Vec<&CoreNote> =
            members.iter().filter_map(|i| core.notes.get(*i)).collect();
        let member_pseudo: Vec<ScoreNote> = member_refs.iter().map(|m| m.pseudo()).collect();
        let member_refs2: Vec<&ScoreNote> = member_pseudo.iter().collect();
        let stem_dir = auto_stem_direction(&n.pseudo(), &clef, &member_refs2)
            .unwrap_or(if y_sp < 2.0 { Stem::Down } else { Stem::Up });

        let is_whole_like = matches!(
            n.note_type,
            Some(NoteType::Whole | NoteType::Breve | NoteType::Long)
        );
        let stem_len = 3.5 * sp;
        let attach_dx = 0.53 * sp;
        if !is_whole_like && stem_dir != Stem::None {
            let (sx, sy, tip_y) = if stem_dir == Stem::Down {
                (center_x - attach_dx, y + 0.16 * sp, y + stem_len)
            } else {
                (center_x + attach_dx, y - 0.16 * sp, y - stem_len)
            };
            result.lines.push(PlacedLine {
                page,
                system,
                measure: Some(measure_id),
                note_id: Some(n.note_id),
                kind: LineKind::Stem,
                x1: sx,
                y1: sy,
                x2: sx,
                y2: tip_y,
                thickness: 0.12 * sp,
            });
            stem_tips.insert(n.note_id, (sx, tip_y, stem_len, stem_dir));

            // 自動ビームに含まれない 8 分以上の単独音符には旗を付ける。
            let level = beam_level(n.note_type);
            if level > 0 && !in_auto_beam.contains(&n.note_id) {
                let flag_code = match (stem_dir, level) {
                    (Stem::Down, 1) => cp::FLAG_8TH_DOWN,
                    (_, 1) => cp::FLAG_8TH_UP,
                    (Stem::Down, 2) => cp::FLAG_16TH_DOWN,
                    (_, 2) => cp::FLAG_16TH_UP,
                    (Stem::Down, _) => cp::FLAG_16TH_DOWN,
                    (_, _) => cp::FLAG_16TH_UP,
                };
                if let Some(fg) = glyph_metrics(flag_code) {
                    result.glyphs.push(PlacedGlyph {
                        page,
                        system,
                        measure: Some(measure_id),
                        staff: n.staff,
                        note_id: Some(n.note_id),
                        role: GlyphRole::Flag,
                        code: flag_code,
                        name: fg.name,
                        x: sx
                            - if stem_dir == Stem::Down {
                                0.9 * sp
                            } else {
                                0.0
                            },
                        y: tip_y,
                        em_px: em,
                        advance_px: fg.advance * sp,
                    });
                }
            }
        }

        // 付点。
        for d in 0..n.dots {
            if let Some(dot) = glyph_metrics(cp::AUGMENTATION_DOT) {
                let on_line = y_sp.fract().abs() < 1e-6;
                let dot_y = if on_line { y - 0.5 * sp } else { y };
                result.glyphs.push(PlacedGlyph {
                    page,
                    system,
                    measure: Some(measure_id),
                    staff: n.staff,
                    note_id: Some(n.note_id),
                    role: GlyphRole::Dot,
                    code: cp::AUGMENTATION_DOT,
                    name: dot.name,
                    x: center_x + (g.advance * 0.5 + 0.12 + 0.38 * d as f64) * sp,
                    y: dot_y,
                    em_px: em,
                    advance_px: dot.advance * sp,
                });
            }
        }

        // アーティキュレーション。
        for a in &n.articulations {
            use kss_score_model::Articulation;
            let above = stem_dir != Stem::Down;
            let (acode, dy) = match a {
                Articulation::Staccato => (
                    if above {
                        cp::ARTIC_STACCATO_ABOVE
                    } else {
                        cp::ARTIC_STACCATO_BELOW
                    },
                    if above { -2.5 } else { 2.5 },
                ),
                Articulation::Accent | Articulation::StrongAccent | Articulation::Marcato => (
                    if above {
                        cp::ARTIC_ACCENT_ABOVE
                    } else {
                        cp::ARTIC_ACCENT_BELOW
                    },
                    if above { -3.0 } else { 3.0 },
                ),
                Articulation::Tenuto | Articulation::DetachedLegato => (
                    if above {
                        cp::ARTIC_TENUTO_ABOVE
                    } else {
                        cp::ARTIC_TENUTO_BELOW
                    },
                    if above { -2.8 } else { 2.8 },
                ),
                _ => continue,
            };
            if let Some(ag) = glyph_metrics(acode) {
                result.glyphs.push(PlacedGlyph {
                    page,
                    system,
                    measure: Some(measure_id),
                    staff: n.staff,
                    note_id: Some(n.note_id),
                    role: GlyphRole::Articulation,
                    code: acode,
                    name: ag.name,
                    x: center_x - ag.advance * sp * 0.5,
                    y: y + dy * sp,
                    em_px: em,
                    advance_px: ag.advance * sp,
                });
            }
        }

        // 歌詞。
        if let Some(lyric) = n.lyrics.first() {
            let text = lyric.text.clone();
            if !text.is_empty() {
                let text_w = text.chars().count() as f64 * 0.55 * sp;
                result.texts.push(PlacedText {
                    page,
                    system,
                    measure: Some(measure_id),
                    note_id: Some(n.note_id),
                    role: TextRole::Lyric,
                    text,
                    x: center_x - text_w * 0.5,
                    y: staff_top + 4.0 * sp + 5.0 * sp,
                    size_px: 1.25 * sp,
                });
            }
        }

        let anchor = NoteLayout {
            note_id: n.note_id,
            measure_id,
            measure_index: core.measure_index,
            page,
            system,
            staff: n.staff,
            voice: n.voice,
            x: center_x,
            y,
            tick_start,
            tick_end,
            is_rest: false,
        };
        note_anchors.insert(n.note_id, anchor.clone());
        result.notes.push(anchor);
    }

    // 自動ビーム線。
    for group in &beam_groups {
        let ids: Vec<ScoreNoteId> = group
            .note_indices
            .iter()
            .filter_map(|i| core.notes.get(*i).map(|n| n.note_id))
            .collect();
        if ids.len() < 2 {
            continue;
        }
        let tips: Vec<(f64, f64, f64, Stem)> = ids
            .iter()
            .filter_map(|id| stem_tips.get(id).copied())
            .collect();
        if tips.len() < 2 {
            continue;
        }
        let (x1, y1) = (tips[0].0, tips[0].1);
        let (x2, y2) = (tips[tips.len() - 1].0, tips[tips.len() - 1].1);
        for level in 0..group.max_level {
            let offset = level as f64 * 0.55 * sp;
            let dy = match tips[0].3 {
                Stem::Down => offset,
                _ => -offset,
            };
            result.lines.push(PlacedLine {
                page,
                system,
                measure: Some(measure_id),
                note_id: Some(ids[0]),
                kind: LineKind::Beam,
                x1,
                y1: y1 + dy,
                x2,
                y2: y2 + dy,
                thickness: 0.5 * sp,
            });
        }
    }

    // 小節内の指示（強弱・テンポ・言葉）を配置する。
    render_measure_directions(result, core, page, system, content_x, staff_tops, options);
    let _ = note_anchors;
}

#[allow(clippy::too_many_arguments)]
fn add_ledger_lines(
    result: &mut LayoutResult,
    page: usize,
    system: usize,
    measure_id: MeasureId,
    note_id: ScoreNoteId,
    center_x: f64,
    staff_top: f64,
    y_sp: f64,
    sp: f64,
) {
    let half_w = 0.95 * sp;
    if y_sp < -1e-6 {
        let mut l = -1.0;
        while y_sp <= l + 1e-6 && l >= -8.0 {
            result.lines.push(PlacedLine {
                page,
                system,
                measure: Some(measure_id),
                note_id: Some(note_id),
                kind: LineKind::Ledger,
                x1: center_x - half_w,
                y1: staff_top + l * sp,
                x2: center_x + half_w,
                y2: staff_top + l * sp,
                thickness: 0.14 * sp,
            });
            l -= 1.0;
        }
    } else if y_sp > 4.0 + 1e-6 {
        let mut l = 5.0;
        while y_sp >= l - 1e-6 && l <= 12.0 {
            result.lines.push(PlacedLine {
                page,
                system,
                measure: Some(measure_id),
                note_id: Some(note_id),
                kind: LineKind::Ledger,
                x1: center_x - half_w,
                y1: staff_top + l * sp,
                x2: center_x + half_w,
                y2: staff_top + l * sp,
                thickness: 0.14 * sp,
            });
            l += 1.0;
        }
    }
}

fn render_measure_directions(
    result: &mut LayoutResult,
    core: &CoreMeasure,
    page: usize,
    system: usize,
    content_x: f64,
    staff_tops: &[f64],
    options: &LayoutOptions,
) {
    let sp = options.staff_space;
    // 1 em = STAFF_SPACES_PER_EM staff spaces（SMuFL）。描画側はこの em_px を
    // そのままフォントサイズとして使い、計測表の staff space 単位と整合させる。
    let em = sp * STAFF_SPACES_PER_EM;
    let measure_id = core.measure_id;
    let top = staff_tops[0];
    let bottom = staff_tops.last().copied().unwrap_or(top) + 4.0 * sp;
    for d in &core.directions {
        let frac = (d.offset_ticks() as f64 / (core.tick_end - core.tick_start).max(1) as f64)
            .clamp(0.0, 1.0);
        let x = content_x + core.content_width * frac;
        match d.kind() {
            DirectionKind::Dynamics(dynamic) => {
                if let Some(code) = dynamic_glyph(dynamic) {
                    if let Some(g) = glyph_metrics(code) {
                        result.glyphs.push(PlacedGlyph {
                            page,
                            system,
                            measure: Some(measure_id),
                            staff: d.staff(),
                            note_id: None,
                            role: GlyphRole::Dynamic,
                            code,
                            name: g.name,
                            x,
                            y: bottom + 2.4 * sp,
                            em_px: em,
                            advance_px: g.advance * sp,
                        });
                    }
                } else {
                    result.texts.push(PlacedText {
                        page,
                        system,
                        measure: Some(measure_id),
                        note_id: None,
                        role: TextRole::DynamicText,
                        text: dynamic.as_str().to_string(),
                        x,
                        y: bottom + 2.4 * sp,
                        size_px: 1.2 * sp,
                    });
                }
            }
            DirectionKind::Words(w) => {
                result.texts.push(PlacedText {
                    page,
                    system,
                    measure: Some(measure_id),
                    note_id: None,
                    role: TextRole::Words,
                    text: w.clone(),
                    x,
                    y: top - 1.5 * sp,
                    size_px: 1.1 * sp,
                });
            }
            DirectionKind::Rehearsal(r) => {
                result.texts.push(PlacedText {
                    page,
                    system,
                    measure: Some(measure_id),
                    note_id: None,
                    role: TextRole::Rehearsal,
                    text: r.clone(),
                    x,
                    y: top - 2.4 * sp,
                    size_px: 1.2 * sp,
                });
            }
            DirectionKind::Metronome {
                beat_unit,
                dots,
                per_minute_micro,
            } => {
                let bpm = *per_minute_micro as f64 / 1_000_000.0;
                let dots_s = "*".repeat(*dots as usize);
                result.texts.push(PlacedText {
                    page,
                    system,
                    measure: Some(measure_id),
                    note_id: None,
                    role: TextRole::Tempo,
                    text: format!("{beat_unit}{dots_s} = {bpm:.0}"),
                    x,
                    y: top - 1.8 * sp,
                    size_px: 1.05 * sp,
                });
            }
            DirectionKind::Wedge { wedge_type, .. } => {
                result.texts.push(PlacedText {
                    page,
                    system,
                    measure: Some(measure_id),
                    note_id: None,
                    role: TextRole::Words,
                    text: format!("wedge:{wedge_type}"),
                    x,
                    y: bottom + 1.4 * sp,
                    size_px: 0.9 * sp,
                });
            }
        }
    }
}

fn render_ties_and_slurs(result: &mut LayoutResult, score: &Score) {
    let layout_by_id: BTreeMap<ScoreNoteId, NoteLayout> = result
        .notes
        .iter()
        .map(|n| (n.note_id, n.clone()))
        .collect();
    let measure_part: BTreeMap<MeasureId, PartId> =
        score.measures().map(|m| (m.id(), m.part_id())).collect();
    let part_of = |n: &kss_score_model::ScoreNote| -> PartId {
        measure_part
            .get(&n.measure_id())
            .copied()
            .unwrap_or(PartId::from_raw(0))
    };
    let mut ordered: Vec<&kss_score_model::ScoreNote> = score.notes().collect();
    ordered.sort_by_key(|n| {
        (
            part_of(n),
            n.staff(),
            n.voice(),
            layout_by_id.get(&n.id()).map(|l| l.tick_start).unwrap_or(0),
            n.id().as_u64(),
        )
    });
    // タイ。
    let mut open_ties: BTreeMap<(PartId, u32, u32, u8), &kss_score_model::ScoreNote> =
        BTreeMap::new();
    for n in &ordered {
        let Some(pitch) = n.midi_pitch() else {
            continue;
        };
        let key = (part_of(n), n.staff(), n.voice(), pitch);
        if n.tie_stop()
            && let Some(start) = open_ties.remove(&key)
        {
            add_curve(result, &layout_by_id, start.id(), n.id(), CurveKind::Tie);
        }
        if n.tie_start() {
            open_ties.insert(key, n);
        }
    }
    // スラー。
    let mut open_slurs: BTreeMap<(PartId, u32, u32, u32), &kss_score_model::ScoreNote> =
        BTreeMap::new();
    for n in &ordered {
        for s in n.slurs() {
            let key = (part_of(n), n.staff(), n.voice(), s.number);
            match s.kind {
                SlurKind::Start => {
                    open_slurs.insert(key, n);
                }
                SlurKind::Stop => {
                    if let Some(start) = open_slurs.remove(&key) {
                        add_curve(result, &layout_by_id, start.id(), n.id(), CurveKind::Slur);
                    }
                }
                SlurKind::Continue => {}
            }
        }
    }
}

fn add_curve(
    result: &mut LayoutResult,
    layout_by_id: &BTreeMap<ScoreNoteId, NoteLayout>,
    from: ScoreNoteId,
    to: ScoreNoteId,
    kind: CurveKind,
) {
    let (Some(a), Some(b)) = (layout_by_id.get(&from), layout_by_id.get(&to)) else {
        return;
    };
    if a.page != b.page || a.system != b.system {
        return;
    }
    let sp = result.options.staff_space;
    let above = a.y < b.y;
    let dy = if above { -1.3 } else { 1.3 } * sp;
    result.curves.push(PlacedCurve {
        page: a.page,
        system: a.system,
        kind,
        from_note: from,
        to_note: to,
        x1: a.x + 0.55 * sp,
        y1: a.y + dy,
        x2: b.x - 0.55 * sp,
        y2: b.y + dy,
        thickness: 0.16 * sp,
    });
}
