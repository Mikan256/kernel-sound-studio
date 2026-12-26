//! MusicXML → 譜面モデル取込。

use std::collections::{BTreeMap, BTreeSet};

use kss_core::{MicroBpm, PPQ, SampleRate, TempoMap, TimeSignature};
use kss_score_model::{
    Accidental, Articulation, Barline, BarlineKind, BeamKind, BeamMark, Clef, Direction,
    DirectionKind, Dynamic, KeyMode, KeySignature, Lyric, Measure, NoteType, Part, PartGroup,
    Repeat, RepeatDirection, Score, ScoreElementKind, ScoreNote, ScoreNoteInit, SlurKind, SlurMark,
    StaffAttributes, Stem, Step, TimeModification, TupletKind, TupletMark,
};

use crate::xml::{self, Node};
use crate::{Result, XmlError};

/// 取込レポート。未対応要素を無言で落とさないための記録。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImportReport {
    /// 未対応のため保持しなかった要素名（重複排除・ソート済み）。
    pub unsupported_elements: Vec<String>,
    /// 割り切れない音価の丸めや複合拍子の切り捨てなど、意味に影響しうる警告。
    pub warnings: Vec<String>,
}

struct Ctx {
    unsupported: BTreeSet<String>,
    warnings: Vec<String>,
    first_divisions: Option<u32>,
}

impl Ctx {
    fn unsupported(&mut self, name: &str) {
        self.unsupported.insert(name.to_string());
    }
    fn warn(&mut self, msg: String) {
        if !self.warnings.contains(&msg) {
            self.warnings.push(msg);
        }
    }
    fn div_to_ticks(&mut self, units: i64, divisions: u32) -> i64 {
        if divisions == 0 {
            return units;
        }
        let num = units as i128 * PPQ as i128;
        let den = divisions as i128;
        let q = num / den;
        let r = num % den;
        if r != 0 {
            self.warn(format!(
                "duration {units} with divisions {divisions} is not integral in ticks; rounded"
            ));
            let rounded = if r * 2 >= den.abs() { q + 1 } else { q };
            return rounded as i64;
        }
        q as i64
    }
}

fn parse_i64(s: &str, what: &str) -> Result<i64> {
    s.trim()
        .parse::<i64>()
        .map_err(|_| XmlError::InvalidScore(format!("{what} is not an integer: {s:?}")))
}
fn parse_i32(s: &str, what: &str) -> Result<i32> {
    s.trim()
        .parse::<i32>()
        .map_err(|_| XmlError::InvalidScore(format!("{what} is not an integer: {s:?}")))
}
fn parse_f64(s: &str, what: &str) -> Result<f64> {
    s.trim()
        .parse::<f64>()
        .map_err(|_| XmlError::InvalidScore(format!("{what} is not a number: {s:?}")))
}

fn staff_number(node: &Node) -> u32 {
    node.attr("number")
        .and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(1)
}

#[derive(Default)]
struct AttrAcc {
    divisions: Option<u32>,
    key: Option<KeySignature>,
    time: Option<TimeSignature>,
    clefs: Vec<Clef>,
    staves: Option<u32>,
}
impl AttrAcc {
    fn is_empty(&self) -> bool {
        self.divisions.is_none()
            && self.key.is_none()
            && self.time.is_none()
            && self.clefs.is_empty()
            && self.staves.is_none()
    }
}

/// MusicXML 文字列を取り込む。
pub fn import_str(
    input: &str,
    sample_rate: SampleRate,
    default_bpm: MicroBpm,
) -> Result<(Score, ImportReport)> {
    let root = xml::parse(input)?;
    import_root(&root, sample_rate, default_bpm)
}

/// MusicXML ファイルを取り込む。
pub fn import_file(
    path: &std::path::Path,
    sample_rate: SampleRate,
    default_bpm: MicroBpm,
) -> Result<(Score, ImportReport)> {
    let text = std::fs::read_to_string(path).map_err(|source| XmlError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    import_str(&text, sample_rate, default_bpm)
}

fn import_root(
    root: &Node,
    sample_rate: SampleRate,
    default_bpm: MicroBpm,
) -> Result<(Score, ImportReport)> {
    if root.name != "score-partwise" {
        return Err(XmlError::InvalidScore(format!(
            "unsupported root element <{}> (expected <score-partwise>)",
            root.name
        )));
    }
    let mut ctx = Ctx {
        unsupported: BTreeSet::new(),
        warnings: Vec::new(),
        first_divisions: None,
    };
    let title = root
        .child("work")
        .and_then(|w| w.child("work-title"))
        .map(|n| n.text_trimmed().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            root.child("movement-title")
                .map(|n| n.text_trimmed().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_default();
    let title = if title.is_empty() {
        // MuseScore はタイトルを credit-words にも書くためフォールバックする。
        root.children_named("credit")
            .find_map(|c| c.child("credit-words"))
            .map(|n| n.text_trimmed().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or(title)
    } else {
        title
    };
    if root.has_child("credit") {
        ctx.unsupported("credit");
    }
    if root.has_child("defaults") {
        ctx.unsupported("defaults");
    }

    let alloc = Score::new("", sample_rate, default_bpm);

    // ---- part-list ----
    let mut parts: Vec<Part> = Vec::new();
    let mut part_groups: Vec<PartGroup> = Vec::new();
    if let Some(list) = root.child("part-list") {
        struct OpenGroup {
            number: u32,
            group_symbol: Option<String>,
            group_barline: Option<String>,
            group_name: Option<String>,
            group_abbreviation: Option<String>,
            start_part: Option<String>,
            last_part: Option<String>,
        }
        let mut open_groups: BTreeMap<u32, OpenGroup> = BTreeMap::new();
        for child in &list.children {
            match child.name.as_str() {
                "score-part" => {
                    let xml_id = child.attr("id").unwrap_or("").to_string();
                    let name = child.child_text("part-name").to_string();
                    let abbrev = {
                        let s = child.child_text("part-abbreviation");
                        if s.is_empty() {
                            None
                        } else {
                            Some(s.to_string())
                        }
                    };
                    let instrument = child
                        .child("score-instrument")
                        .map(|si| si.child_text("instrument-name").to_string())
                        .filter(|s| !s.is_empty());
                    for extra in child.children_named("midi-device") {
                        let _ = extra;
                        ctx.unsupported("midi-device");
                    }
                    if child.has_child("midi-instrument") {
                        ctx.unsupported("midi-instrument");
                    }
                    // 開いているグループの範囲にこのパートを含める。
                    for g in open_groups.values_mut() {
                        if g.start_part.is_none() {
                            g.start_part = Some(xml_id.clone());
                        }
                        g.last_part = Some(xml_id.clone());
                    }
                    let id = alloc.alloc_part_id();
                    parts.push(Part::new(id, xml_id, name, abbrev, instrument, 1)?);
                }
                "part-group" => {
                    let kind = child.attr("type").unwrap_or("start");
                    let number = child
                        .attr("number")
                        .and_then(|s| s.trim().parse::<u32>().ok())
                        .unwrap_or(1);
                    match kind {
                        "start" => {
                            let mut g = OpenGroup {
                                number,
                                group_symbol: None,
                                group_barline: None,
                                group_name: None,
                                group_abbreviation: None,
                                start_part: None,
                                last_part: None,
                            };
                            for sub in &child.children {
                                match sub.name.as_str() {
                                    "group-symbol" => {
                                        let v = sub.text_trimmed();
                                        if !v.is_empty() {
                                            g.group_symbol = Some(v.to_string());
                                        }
                                    }
                                    "group-barline" => {
                                        let v = sub.text_trimmed();
                                        if !v.is_empty() {
                                            g.group_barline = Some(v.to_string());
                                        }
                                    }
                                    "group-name" => {
                                        let v = sub.text_trimmed();
                                        if !v.is_empty() {
                                            g.group_name = Some(v.to_string());
                                        }
                                    }
                                    "group-abbreviation" => {
                                        let v = sub.text_trimmed();
                                        if !v.is_empty() {
                                            g.group_abbreviation = Some(v.to_string());
                                        }
                                    }
                                    other => {
                                        ctx.unsupported(&format!("part-group/{other}"));
                                    }
                                }
                            }
                            if open_groups.insert(number, g).is_some() {
                                ctx.warn(format!(
                                    "part-group {number} started twice without stop; replaced"
                                ));
                            }
                        }
                        "stop" => {
                            if let Some(g) = open_groups.remove(&number) {
                                if let Some(start) = g.start_part {
                                    part_groups.push(PartGroup {
                                        number: g.number,
                                        group_symbol: g.group_symbol,
                                        group_barline: g.group_barline,
                                        group_name: g.group_name,
                                        group_abbreviation: g.group_abbreviation,
                                        start_part: start,
                                        end_part: g.last_part.unwrap_or_default(),
                                    });
                                } else {
                                    ctx.warn(format!(
                                        "part-group {number} contains no parts; skipped"
                                    ));
                                }
                            } else {
                                ctx.warn(format!(
                                    "part-group {number} stop without start; ignored"
                                ));
                            }
                        }
                        other => {
                            ctx.warn(format!("unknown part-group type {other:?}; ignored"));
                        }
                    }
                }
                other => ctx.unsupported(other),
            }
        }
        for (number, g) in open_groups {
            ctx.warn(format!("part-group {number} was not closed; ignored"));
            let _ = g;
        }
    }
    let part_nodes: Vec<&Node> = root.children_named("part").collect();
    if parts.is_empty() {
        for p in &part_nodes {
            let xml_id = p.attr("id").unwrap_or("").to_string();
            let id = alloc.alloc_part_id();
            parts.push(Part::new(id, xml_id, "", None, None, 1)?);
        }
    }
    let part_id_by_xml: BTreeMap<String, kss_score_model::PartId> = parts
        .iter()
        .map(|p| (p.xml_id().to_string(), p.id()))
        .collect();

    let mut measures: Vec<Measure> = Vec::new();
    let mut notes: Vec<ScoreNote> = Vec::new();
    let mut directions: Vec<Direction> = Vec::new();
    let mut attributes: Vec<StaffAttributes> = Vec::new();
    let mut staff_counts: BTreeMap<String, u32> = BTreeMap::new();

    for part_node in &part_nodes {
        let xml_id = part_node.attr("id").unwrap_or("").to_string();
        let Some(&part_id) = part_id_by_xml.get(&xml_id) else {
            ctx.warn(format!("part {xml_id:?} has no score-part entry; skipped"));
            continue;
        };
        let mut divisions: u32 = PPQ as u32;
        let measure_nodes: Vec<&Node> = part_node.children_named("measure").collect();
        for (index, mnode) in measure_nodes.iter().enumerate() {
            let measure_id = alloc.alloc_measure_id();
            let number = mnode.attr("number").unwrap_or("").to_string();
            let width = mnode
                .attr("width")
                .and_then(|s| s.trim().parse::<f64>().ok());
            let implicit = mnode.attr("implicit").map(|s| s.trim() == "yes");
            let mut measure = Measure::new(
                measure_id,
                part_id,
                index as u32,
                if number.is_empty() {
                    (index + 1).to_string()
                } else {
                    number
                },
                width,
                implicit,
            );

            let mut accs: BTreeMap<u32, AttrAcc> = BTreeMap::new();
            let mut cursor: i64 = 0;
            let mut last_onset: i64 = 0;

            for child in &mnode.children {
                match child.name.as_str() {
                    "attributes" => parse_attributes(
                        child,
                        &mut divisions,
                        &mut accs,
                        &mut ctx,
                        &mut staff_counts,
                        &xml_id,
                    )?,
                    "note" => {
                        let (new_cursor, new_onset) = parse_note(
                            child,
                            &alloc,
                            measure_id,
                            divisions,
                            cursor,
                            last_onset,
                            &mut ctx,
                            &mut notes,
                            &mut staff_counts,
                            &xml_id,
                        )?;
                        cursor = new_cursor;
                        last_onset = new_onset;
                    }
                    "backup" => {
                        if let Some(d) = child.child("duration") {
                            let units = parse_i64(d.text_trimmed(), "backup duration")?;
                            cursor -= ctx.div_to_ticks(units, divisions);
                            if cursor < 0 {
                                ctx.warn("backup moved cursor before measure start".into());
                                cursor = 0;
                            }
                        }
                    }
                    "forward" => {
                        if let Some(d) = child.child("duration") {
                            let units = parse_i64(d.text_trimmed(), "forward duration")?;
                            cursor += ctx.div_to_ticks(units, divisions);
                        }
                        if let Some(s) = child.child("staff") {
                            let st = staff_number(s);
                            note_staff(&mut staff_counts, &xml_id, st);
                        }
                    }
                    "direction" => {
                        parse_direction(
                            child,
                            &alloc,
                            measure_id,
                            divisions,
                            cursor,
                            &mut ctx,
                            &mut directions,
                            &mut staff_counts,
                            &xml_id,
                        )?;
                    }
                    "barline" => {
                        let (barline, loc) = parse_barline(child, &mut ctx)?;
                        let loc = loc.as_deref().unwrap_or("right");
                        if loc == "left" || loc == "middle" {
                            measure.set_left_barline(Some(barline));
                        } else {
                            measure.set_right_barline(Some(barline));
                        }
                    }
                    "sound" => {
                        if let Some(t) = child.attr("tempo") {
                            let per2006 = parse_f64(t, "sound tempo")?;
                            let micro = (per2006 * 1_000_000.0).round() as i64;
                            let did = alloc.alloc_direction_id();
                            directions.push(Direction::new(
                                did,
                                measure_id,
                                1,
                                cursor.max(0),
                                DirectionKind::Metronome {
                                    beat_unit: "quarter".into(),
                                    dots: 0,
                                    per_minute_micro: micro,
                                },
                            )?);
                        } else {
                            ctx.unsupported("sound");
                        }
                    }
                    "harmony" | "figured-bass" | "print" | "listening" | "measure-style" => {
                        ctx.unsupported(&child.name.clone());
                    }
                    other => {
                        ctx.unsupported(other);
                    }
                }
            }

            for (staff, acc) in accs {
                if acc.is_empty() {
                    continue;
                }
                let aid = alloc.alloc_attributes_id();
                attributes.push(StaffAttributes::new(
                    aid,
                    measure_id,
                    staff,
                    acc.divisions,
                    acc.key,
                    acc.time,
                    acc.clefs,
                    acc.staves,
                )?);
            }
            measures.push(measure);
        }
    }

    // パートのスタッフ数を確定する。
    let mut final_parts: Vec<Part> = Vec::new();
    for p in parts {
        let count = staff_counts.get(p.xml_id()).copied().unwrap_or(1).max(1);
        final_parts.push(Part::new(
            p.id(),
            p.xml_id().to_string(),
            p.name().to_string(),
            p.abbreviation().map(str::to_string),
            p.instrument_name().map(str::to_string),
            count,
        )?);
    }

    let divisions = ctx.first_divisions.unwrap_or(PPQ as u32);
    // 第一遍: 仮テンポで構築し、小節開始位置からテンポマップを作る。
    let provisional = Score::from_collections_with_part_groups(
        title.clone(),
        TempoMap::new(sample_rate, default_bpm),
        divisions,
        final_parts.clone(),
        measures.clone(),
        notes.clone(),
        directions.clone(),
        attributes.clone(),
        part_groups.clone(),
    )?;
    let tempo_map = build_tempo_map(&provisional, sample_rate, default_bpm);
    let score = Score::from_collections_with_part_groups(
        title,
        tempo_map,
        divisions,
        final_parts,
        measures,
        notes,
        directions,
        attributes,
        part_groups,
    )?;

    Ok((
        score,
        ImportReport {
            unsupported_elements: ctx.unsupported.into_iter().collect(),
            warnings: ctx.warnings,
        },
    ))
}

fn note_staff(counts: &mut BTreeMap<String, u32>, xml_id: &str, staff: u32) {
    let e = counts.entry(xml_id.to_string()).or_insert(1);
    *e = (*e).max(staff.max(1));
}

fn build_tempo_map(score: &Score, sr: SampleRate, default_bpm: MicroBpm) -> TempoMap {
    let starts: BTreeMap<u32, i64> = score.measure_start_ticks().into_iter().collect();
    let mut events: Vec<kss_core::TempoEvent> = Vec::new();
    for d in score.directions() {
        let Some(bpm) = d.kind().tempo_micro_bpm() else {
            continue;
        };
        let Some(m) = score.measure(d.measure_id()) else {
            continue;
        };
        let Some(start) = starts.get(&m.index()) else {
            continue;
        };
        let tick = start.saturating_add(d.offset_ticks());
        if tick < 0 || events.iter().any(|e| e.tick.get() == tick) {
            continue;
        }
        events.push(kss_core::TempoEvent {
            tick: kss_core::TickPos(tick),
            bpm,
        });
    }
    if events.is_empty() {
        TempoMap::new(sr, default_bpm)
    } else {
        TempoMap::from_events(sr, events).unwrap_or_else(|_| TempoMap::new(sr, default_bpm))
    }
}

fn parse_attributes(
    node: &Node,
    divisions: &mut u32,
    accs: &mut BTreeMap<u32, AttrAcc>,
    ctx: &mut Ctx,
    staff_counts: &mut BTreeMap<String, u32>,
    xml_id: &str,
) -> Result<()> {
    for child in &node.children {
        match child.name.as_str() {
            "divisions" => {
                let v = parse_i32(child.text_trimmed(), "divisions")?;
                if v <= 0 {
                    return Err(XmlError::InvalidScore(format!(
                        "divisions must be positive, got {v}"
                    )));
                }
                *divisions = v as u32;
                if ctx.first_divisions.is_none() {
                    ctx.first_divisions = Some(v as u32);
                }
                accs.entry(1).or_default().divisions = Some(v as u32);
            }
            "key" => {
                let staff = staff_number(child);
                note_staff(staff_counts, xml_id, staff);
                let fifths = parse_i32(child.child_text("fifths"), "key fifths")?;
                let mode_text = child.child_text("mode");
                let mode = if mode_text.is_empty() || mode_text == "none" {
                    None
                } else {
                    Some(KeyMode::from_str(mode_text))
                };
                // キャンセル要素等は未対応として記録する。
                for sub in &child.children {
                    if !matches!(sub.name.as_str(), "fifths" | "mode") {
                        ctx.unsupported(&format!("key/{}", sub.name));
                    }
                }
                accs.entry(staff).or_default().key = Some(KeySignature { fifths, mode });
            }
            "time" => {
                let staff = staff_number(child);
                note_staff(staff_counts, xml_id, staff);
                let beats_nodes: Vec<&Node> = child.children_named("beats").collect();
                let unit_nodes: Vec<&Node> = child.children_named("beat-unit").collect();
                if beats_nodes.len() > 1 || unit_nodes.len() > 1 {
                    ctx.warn("composite time signature: only the first term is kept".into());
                    ctx.unsupported("composite time signature");
                }
                let beats = beats_nodes
                    .first()
                    .map(|n| parse_i32(n.text_trimmed(), "time beats"))
                    .transpose()?
                    .unwrap_or(4);
                let unit = unit_nodes
                    .first()
                    .map(|n| parse_i32(n.text_trimmed(), "time beat-unit"))
                    .transpose()?
                    .unwrap_or(4);
                let ts = TimeSignature::new(beats as u32, unit as u32).map_err(|e| {
                    XmlError::InvalidScore(format!("invalid time signature {beats}/{unit}: {e}"))
                })?;
                accs.entry(staff).or_default().time = Some(ts);
                for sub in &child.children {
                    if !matches!(sub.name.as_str(), "beats" | "beat-unit" | "beat-unit-dot") {
                        ctx.unsupported(&format!("time/{}", sub.name));
                    }
                }
                if child.has_child("beat-unit-dot") {
                    ctx.warn("dotted beat-unit in time signature is not kept".into());
                }
            }
            "clef" => {
                let staff = staff_number(child);
                note_staff(staff_counts, xml_id, staff);
                let sign = child.child_text("sign").to_string();
                let line = child
                    .child("line")
                    .map(|n| parse_i32(n.text_trimmed(), "clef line"))
                    .transpose()?;
                let oct = child
                    .child("clef-octave-change")
                    .map(|n| parse_i32(n.text_trimmed(), "clef-octave-change"))
                    .transpose()?
                    .unwrap_or(0);
                accs.entry(staff).or_default().clefs.push(Clef {
                    sign,
                    line,
                    clef_octave_change: oct,
                });
            }
            "staves" => {
                let v = parse_i32(child.text_trimmed(), "staves")?;
                if v <= 0 {
                    return Err(XmlError::InvalidScore(format!(
                        "staves must be positive, got {v}"
                    )));
                }
                note_staff(staff_counts, xml_id, v as u32);
                accs.entry(1).or_default().staves = Some(v as u32);
            }
            other => {
                ctx.unsupported(other);
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn parse_note(
    node: &Node,
    alloc: &Score,
    measure_id: kss_score_model::MeasureId,
    divisions: u32,
    cursor: i64,
    last_onset: i64,
    ctx: &mut Ctx,
    notes: &mut Vec<ScoreNote>,
    staff_counts: &mut BTreeMap<String, u32>,
    xml_id: &str,
) -> Result<(i64, i64)> {
    if node.has_child("grace") {
        ctx.unsupported("grace");
        return Ok((cursor, last_onset));
    }
    if node.has_child("cue") {
        ctx.unsupported("cue");
        return Ok((cursor, last_onset));
    }
    let is_chord = node.has_child("chord");
    // 直下の未知要素は記録する（renown なもの以外）。
    const KNOWN: &[&str] = &[
        "chord",
        "grace",
        "cue",
        "pitch",
        "rest",
        "unpitched",
        "duration",
        "tie",
        "voice",
        "type",
        "dot",
        "accidental",
        "time-modification",
        "stem",
        "notehead",
        "staff",
        "beam",
        "notations",
        "lyric",
        "footnote",
        "level",
    ];
    for c in &node.children {
        if !KNOWN.contains(&c.name.as_str()) {
            ctx.unsupported(&c.name.clone());
        }
    }
    if node.has_child("unpitched") {
        ctx.unsupported("unpitched");
        return Ok((cursor, last_onset));
    }

    let duration_node = node.child("duration").ok_or_else(|| {
        XmlError::InvalidScore("note without <duration> (grace notes are unsupported)".into())
    })?;
    let units = parse_i64(duration_node.text_trimmed(), "note duration")?;
    let duration_ticks = ctx.div_to_ticks(units, divisions);
    if duration_ticks <= 0 {
        return Err(XmlError::InvalidScore(format!(
            "note duration must be positive, got {duration_ticks} ticks"
        )));
    }

    let (kind, is_rest_measure) = if let Some(rest) = node.child("rest") {
        let measure_rest = rest.attr("measure").is_some_and(|v| v == "yes");
        if rest.has_child("display-step") || rest.has_child("display-octave") {
            ctx.unsupported("rest/display-step");
        }
        (ScoreElementKind::Rest, measure_rest)
    } else if let Some(pitch) = node.child("pitch") {
        let step = Step::from_str(pitch.child_text("step"))?;
        let alter_text = pitch.child_text("alter");
        let alter_centi = if alter_text.is_empty() {
            0
        } else {
            (parse_f64(alter_text, "pitch alter")? * 100.0).round() as i32
        };
        let octave = parse_i32(pitch.child_text("octave"), "pitch octave")?;
        let accidental = node.child("accidental").map(|a| {
            let s = a.text_trimmed();
            let acc = Accidental::from_str(s);
            if matches!(acc, Accidental::Other) {
                ctx.warn(format!("unknown accidental {s:?} mapped to nearest form"));
            }
            acc
        });
        (
            ScoreElementKind::Note {
                step,
                alter_centi,
                octave,
                accidental,
            },
            false,
        )
    } else {
        return Err(XmlError::InvalidScore(
            "note has neither <pitch> nor <rest>".into(),
        ));
    };

    let voice = node
        .child("voice")
        .map(|v| parse_i32(v.text_trimmed(), "voice"))
        .transpose()?
        .unwrap_or(1);
    let voice = if voice <= 0 { 1 } else { voice as u32 };
    let staff = node
        .child("staff")
        .map(|v| parse_i32(v.text_trimmed(), "staff"))
        .transpose()?
        .unwrap_or(1);
    let staff = if staff <= 0 { 1 } else { staff as u32 };
    note_staff(staff_counts, xml_id, staff);

    let note_type = if is_rest_measure {
        // 全小節休符は「全休符」として正規化する（全休符として中央配置・往復可能）。
        Some(NoteType::Whole)
    } else {
        match node.child("type") {
            Some(t) => {
                let s = t.text_trimmed();
                match NoteType::from_str(s) {
                    Ok(v) => Some(v),
                    Err(_) => {
                        ctx.warn(format!("unknown note type {s:?}; type omitted"));
                        None
                    }
                }
            }
            None => None,
        }
    };
    let dots = node.children_named("dot").count() as u8;

    let time_modification = match node.child("time-modification") {
        Some(tm) => {
            let actual = parse_i32(tm.child_text("actual-notes"), "actual-notes")?;
            let normal = parse_i32(tm.child_text("normal-notes"), "normal-notes")?;
            if tm.has_child("normal-type") || tm.has_child("normal-dot") {
                ctx.unsupported("time-modification/normal-type");
            }
            if actual <= 0 || normal <= 0 {
                return Err(XmlError::InvalidScore(format!(
                    "tuplet actual/normal must be positive, got {actual}/{normal}"
                )));
            }
            Some(TimeModification {
                actual_notes: actual as u32,
                normal_notes: normal as u32,
            })
        }
        None => None,
    };

    let mut tie_start = false;
    let mut tie_stop = false;
    for tie in node.children_named("tie") {
        match tie.attr("type").unwrap_or("") {
            "start" => tie_start = true,
            "stop" => tie_stop = true,
            other => ctx.warn(format!("unknown tie type {other:?}")),
        }
    }

    let mut beams: Vec<BeamMark> = Vec::new();
    for beam in node.children_named("beam") {
        let number = beam
            .attr("number")
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(1);
        let kind = match beam.text_trimmed() {
            "begin" => BeamKind::Begin,
            "continue" => BeamKind::Continue,
            "end" => BeamKind::End,
            "forward hook" => BeamKind::ForwardHook,
            "backward hook" => BeamKind::BackwardHook,
            other => {
                ctx.warn(format!("unknown beam kind {other:?}"));
                BeamKind::Continue
            }
        };
        beams.push(BeamMark { number, kind });
    }

    let mut slurs: Vec<SlurMark> = Vec::new();
    let mut articulations: Vec<Articulation> = Vec::new();
    let mut tuplet_marks: Vec<TupletMark> = Vec::new();
    for notations in node.children_named("notations") {
        for sub in &notations.children {
            match sub.name.as_str() {
                "tied" => match sub.attr("type").unwrap_or("") {
                    "start" => tie_start = true,
                    "stop" => tie_stop = true,
                    _ => {}
                },
                "slur" => {
                    let number = sub
                        .attr("number")
                        .and_then(|s| s.trim().parse::<u32>().ok())
                        .unwrap_or(1);
                    let kind = match sub.attr("type").unwrap_or("") {
                        "start" => SlurKind::Start,
                        "stop" => SlurKind::Stop,
                        "continue" => SlurKind::Continue,
                        _ => SlurKind::Continue,
                    };
                    slurs.push(SlurMark { number, kind });
                }
                "articulations" => {
                    for a in &sub.children {
                        articulations.push(Articulation::from_str(&a.name));
                    }
                }
                "tuplet" => {
                    let number = sub
                        .attr("number")
                        .and_then(|s| s.trim().parse::<u32>().ok())
                        .unwrap_or(1);
                    let kind = match sub.attr("type").unwrap_or("") {
                        "start" => TupletKind::Start,
                        "stop" => TupletKind::Stop,
                        "continue" => TupletKind::Continue,
                        _ => TupletKind::Start,
                    };
                    let bracket = sub.attr("bracket").map(|s| s == "yes");
                    let show_number = sub.attr("show-number").map(str::to_string);
                    // tuplet-actual/number の子要素があれば保持する。
                    let actual_notes = sub
                        .child("tuplet-actual")
                        .and_then(|a| a.child("tuplet-number"))
                        .and_then(|n| n.text_trimmed().parse::<u32>().ok());
                    let normal_notes = sub
                        .child("tuplet-normal")
                        .and_then(|a| a.child("tuplet-number"))
                        .and_then(|n| n.text_trimmed().parse::<u32>().ok());
                    tuplet_marks.push(TupletMark {
                        kind,
                        number,
                        bracket,
                        show_number,
                        actual_notes,
                        normal_notes,
                    });
                }
                other => {
                    ctx.unsupported(other);
                }
            }
        }
    }

    let mut lyrics: Vec<Lyric> = Vec::new();
    for lyric in node.children_named("lyric") {
        if lyric.has_child("extend") {
            ctx.unsupported("lyric/extend");
        }
        if lyric.has_child("elision") {
            ctx.unsupported("lyric/elision");
        }
        let text = lyric
            .child("text")
            .map(|t| t.text.clone())
            .unwrap_or_default();
        lyrics.push(Lyric {
            number: lyric.attr("number").map(str::to_string),
            syllabic: lyric
                .child("syllabic")
                .map(|s| s.text_trimmed().to_string()),
            text,
        });
    }

    let stem = node
        .child("stem")
        .and_then(|s| Stem::from_str(s.text_trimmed()));
    #[allow(clippy::collapsible_if)]
    if let Some(nh) = node.child("notehead") {
        if nh.text_trimmed() != "normal" && !nh.text_trimmed().is_empty() {
            ctx.unsupported("notehead");
        }
    }

    // オフセット: 和音は直前音符の開始位置、通常は現在カーソル。
    let onset = if is_chord { last_onset } else { cursor };
    let new_cursor = if is_chord {
        cursor
    } else {
        onset.saturating_add(duration_ticks)
    };

    let id = alloc.alloc_note_id();
    let note = ScoreNote::new(
        id,
        ScoreNoteInit {
            measure_id: Some(measure_id),
            staff,
            voice,
            offset_ticks: onset,
            duration_ticks,
            is_chord_tone: is_chord,
            kind: Some(kind),
            note_type,
            dots,
            time_modification,
            tuplet_marks,
            tie_start,
            tie_stop,
            beams,
            slurs,
            articulations,
            lyrics,
            stem,
        },
    )?;
    notes.push(note);
    Ok((new_cursor, onset))
}

fn parse_barline(node: &Node, ctx: &mut Ctx) -> Result<(Barline, Option<String>)> {
    let location = node.attr("location").map(str::to_string);
    let mut kind = BarlineKind::Regular;
    let mut repeat: Option<Repeat> = None;
    for child in &node.children {
        match child.name.as_str() {
            "bar-style" => {
                let s = child.text_trimmed();
                kind = BarlineKind::from_str(s).unwrap_or_else(|| {
                    ctx.warn(format!("unknown bar-style {s:?}; treated as regular"));
                    BarlineKind::Regular
                });
            }
            "repeat" => {
                let dir = match child.attr("direction").unwrap_or("") {
                    "backward" => RepeatDirection::Backward,
                    "forward" => RepeatDirection::Forward,
                    other => {
                        ctx.warn(format!("unknown repeat direction {other:?}"));
                        RepeatDirection::Backward
                    }
                };
                let times = child
                    .attr("times")
                    .and_then(|s| s.trim().parse::<u32>().ok())
                    .filter(|v| *v > 0);
                repeat = Some(Repeat {
                    direction: dir,
                    times,
                });
            }
            "ending" => {
                ctx.unsupported("barline/ending");
            }
            other => {
                ctx.unsupported(&format!("barline/{other}"));
            }
        }
    }
    // bar-style が無い小節線（リピートのみ等）は heavy-light/light-heavy を補わない。
    Ok((
        Barline {
            kind,
            location: location.clone(),
            repeat,
        },
        location,
    ))
}

#[allow(clippy::too_many_arguments)]
fn parse_direction(
    node: &Node,
    alloc: &Score,
    measure_id: kss_score_model::MeasureId,
    divisions: u32,
    cursor: i64,
    ctx: &mut Ctx,
    directions: &mut Vec<Direction>,
    staff_counts: &mut BTreeMap<String, u32>,
    xml_id: &str,
) -> Result<()> {
    let staff = node
        .child("staff")
        .map(|s| {
            s.text_trimmed()
                .parse::<u32>()
                .ok()
                .filter(|v| *v > 0)
                .unwrap_or(1)
        })
        .unwrap_or(1);
    note_staff(staff_counts, xml_id, staff);
    let offset_ticks = node
        .child("offset")
        .map(|o| parse_i64(o.text_trimmed(), "direction offset"))
        .transpose()?
        .map(|u| ctx.div_to_ticks(u, divisions))
        .unwrap_or(0);
    let base_offset = (cursor + offset_ticks).max(0);

    let mut made_metronome = false;
    for dt in node.children_named("direction-type") {
        for sub in &dt.children {
            match sub.name.as_str() {
                "dynamics" => {
                    for d in &sub.children {
                        let did = alloc.alloc_direction_id();
                        directions.push(Direction::new(
                            did,
                            measure_id,
                            staff,
                            base_offset,
                            DirectionKind::Dynamics(Dynamic::from_str(&d.name)),
                        )?);
                    }
                }
                "wedge" => {
                    let wedge_type = sub.attr("type").unwrap_or("start").to_string();
                    let spread = sub
                        .attr("spread")
                        .and_then(|s| s.trim().parse::<f64>().ok());
                    let did = alloc.alloc_direction_id();
                    directions.push(Direction::new(
                        did,
                        measure_id,
                        staff,
                        base_offset,
                        DirectionKind::Wedge { wedge_type, spread },
                    )?);
                }
                "words" => {
                    let did = alloc.alloc_direction_id();
                    directions.push(Direction::new(
                        did,
                        measure_id,
                        staff,
                        base_offset,
                        DirectionKind::Words(sub.text.clone()),
                    )?);
                }
                "rehearsal" => {
                    let did = alloc.alloc_direction_id();
                    directions.push(Direction::new(
                        did,
                        measure_id,
                        staff,
                        base_offset,
                        DirectionKind::Rehearsal(sub.text.clone()),
                    )?);
                }
                "metronome" => {
                    if sub.has_child("metronome-relation") {
                        ctx.unsupported("metronome-relation");
                        continue;
                    }
                    let beat_unit = sub.child_text("beat-unit").to_string();
                    let dots = sub.children_named("beat-unit-dot").count() as u8;
                    let per_minute_text = sub.child_text("per-minute");
                    if per_minute_text.is_empty() {
                        ctx.unsupported("metronome without per-minute");
                        continue;
                    }
                    let per = parse_f64(per_minute_text, "metronome per-minute")?;
                    let micro = (per * 1_000_000.0).round() as i64;
                    let did = alloc.alloc_direction_id();
                    directions.push(Direction::new(
                        did,
                        measure_id,
                        staff,
                        base_offset,
                        DirectionKind::Metronome {
                            beat_unit,
                            dots,
                            per_minute_micro: micro,
                        },
                    )?);
                    made_metronome = true;
                }
                other => {
                    ctx.unsupported(other);
                }
            }
        }
    }
    if let Some(sound) = node.child("sound") {
        #[allow(clippy::collapsible_if)]
        if let Some(t) = sound.attr("tempo") {
            if !made_metronome {
                let per = parse_f64(t, "sound tempo")?;
                let micro = (per * 1_000_000.0).round() as i64;
                let did = alloc.alloc_direction_id();
                directions.push(Direction::new(
                    did,
                    measure_id,
                    staff,
                    base_offset,
                    DirectionKind::Metronome {
                        beat_unit: "quarter".into(),
                        dots: 0,
                        per_minute_micro: micro,
                    },
                )?);
            }
        }
        if sound.has_child("midi-instrument") || sound.has_child("midi-device") {
            ctx.unsupported("sound/midi-instrument");
        }
    }
    for child in &node.children {
        if !matches!(
            child.name.as_str(),
            "direction-type"
                | "offset"
                | "footnote"
                | "level"
                | "voice"
                | "staff"
                | "sound"
                | "listening"
        ) {
            ctx.unsupported(&child.name.clone());
        }
    }
    Ok(())
}
