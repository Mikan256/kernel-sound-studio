//! 譜面モデル → MusicXML 書出。

use kss_core::PPQ;
use kss_score_model::{DirectionKind, Measure, Part, Score, ScoreNote};

use crate::xml::{escape_attr, escape_text};

/// 書き出し用 divisions を決める。元の divisions で全音価・全オフセットが割り切れれば
/// それを使い（MuseScore の表記ゆれを抑える）、そうでなければ PPQ を使う。
fn export_divisions(score: &Score) -> u32 {
    let orig = score.divisions();
    if orig == 0 {
        return PPQ as u32;
    }
    let mut values: Vec<i64> = vec![PPQ];
    for n in score.notes() {
        values.push(n.duration_ticks());
        values.push(n.offset_ticks());
    }
    for d in score.directions() {
        values.push(d.offset_ticks());
    }
    for idx in score.measure_indices() {
        values.push(score.measure_duration_ticks(idx));
    }
    let ppq = PPQ as i128;
    let div = orig as i128;
    if div <= 0 {
        return PPQ as u32;
    }
    for v in values {
        if v == 0 {
            continue;
        }
        if (v as i128 * div) % ppq != 0 {
            return PPQ as u32;
        }
    }
    orig
}

fn units(ticks: i64, divisions: u32) -> i64 {
    (ticks as i128 * divisions as i128 / PPQ as i128) as i64
}

fn fmt_micro(micro: i64) -> String {
    if micro % 1_000_000 == 0 {
        format!("{}", micro / 1_000_000)
    } else {
        let s = format!("{:.6}", micro as f64 / 1_000_000.0);
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

struct W {
    s: String,
}
impl W {
    fn new() -> Self {
        W { s: String::new() }
    }
    fn line(&mut self, indent: usize, text: &str) {
        for _ in 0..indent {
            self.s.push_str("  ");
        }
        self.s.push_str(text);
        self.s.push('\n');
    }
    fn elem(&mut self, indent: usize, name: &str, text: &str) {
        self.line(indent, &format!("<{name}>{}</{name}>", escape_text(text)));
    }
    fn empty(&mut self, indent: usize, name: &str) {
        self.line(indent, &format!("<{name}/>"));
    }
}

/// 譜面を MusicXML 文字列へ書き出す（score-partwise 3.1）。
pub fn to_musicxml(score: &Score) -> String {
    let divisions = export_divisions(score);
    let mut w = W::new();
    w.line(0, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    w.line(0, "<!DOCTYPE score-partwise PUBLIC \"-//Recordare//DTD MusicXML 3.1 Partwise//EN\" \"http://www.musicxml.org/dtds/partwise.dtd\">");
    w.line(0, "<score-partwise version=\"3.1\">");

    if !score.title().is_empty() {
        w.line(1, "<work>");
        w.elem(2, "work-title", score.title());
        w.line(1, "</work>");
    }
    w.line(1, "<identification>");
    w.line(2, "<encoding>");
    w.elem(3, "software", "Kernel Sound Studio");
    w.line(2, "</encoding>");
    w.line(1, "</identification>");

    // part-list
    w.line(1, "<part-list>");
    let parts: Vec<&Part> = score.parts().collect();
    let xml_ids: Vec<String> = parts
        .iter()
        .enumerate()
        .map(|(i, part)| {
            if part.xml_id().is_empty() {
                format!("P{}", i + 1)
            } else {
                part.xml_id().to_string()
            }
        })
        .collect();
    let pos_by_xml: std::collections::BTreeMap<&str, usize> = xml_ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    let groups: Vec<(&kss_score_model::PartGroup, usize, usize)> = score
        .part_groups()
        .iter()
        .filter_map(|g| {
            let start = *pos_by_xml.get(g.start_part.as_str())?;
            let end = *pos_by_xml.get(g.end_part.as_str())?;
            Some((g, start, end))
        })
        .collect();
    for (i, part) in parts.iter().enumerate() {
        let xml_id = &xml_ids[i];
        // このパートから始まるグループ。外側（終端が遠い）から開く。
        let mut starts: Vec<&(&kss_score_model::PartGroup, usize, usize)> =
            groups.iter().filter(|(_, s, _)| *s == i).collect();
        starts.sort_by(|a, b| {
            b.2.cmp(&a.2)
                .then(a.0.number.cmp(&b.0.number))
                .then(a.0.start_part.cmp(&b.0.start_part))
        });
        for (g, _, _) in starts {
            write_part_group(&mut w, g, true);
        }
        w.line(2, &format!("<score-part id=\"{}\">", escape_attr(xml_id)));
        w.elem(3, "part-name", part.name());
        if let Some(a) = part.abbreviation() {
            w.elem(3, "part-abbreviation", a);
        }
        if let Some(inst) = part.instrument_name() {
            w.line(
                3,
                &format!("<score-instrument id=\"{}-I1\">", escape_attr(xml_id)),
            );
            w.elem(4, "instrument-name", inst);
            w.line(3, "</score-instrument>");
        }
        w.line(2, "</score-part>");
        // このパートで終わるグループ。内側（後から始まった）から閉じる。
        let mut stops: Vec<&(&kss_score_model::PartGroup, usize, usize)> =
            groups.iter().filter(|(_, _, e)| *e == i).collect();
        stops.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then(b.0.number.cmp(&a.0.number))
                .then(a.0.start_part.cmp(&b.0.start_part))
        });
        for (g, _, _) in stops {
            write_part_group(&mut w, g, false);
        }
    }
    w.line(1, "</part-list>");

    for (part_pos, part) in parts.iter().enumerate() {
        let xml_id = &xml_ids[part_pos];
        w.line(1, &format!("<part id=\"{}\">", escape_attr(xml_id)));
        let measures = score.measures_of_part(part.id());
        for (mi, measure) in measures.iter().enumerate() {
            write_measure(&mut w, score, part, measure, mi == 0, divisions);
        }
        w.line(1, "</part>");
    }

    w.line(0, "</score-partwise>");
    w.s
}

fn write_part_group(w: &mut W, g: &kss_score_model::PartGroup, start: bool) {
    if start {
        w.line(
            2,
            &format!("<part-group type=\"start\" number=\"{}\">", g.number),
        );
        if let Some(symbol) = &g.group_symbol {
            w.elem(3, "group-symbol", symbol);
        }
        if let Some(barline) = &g.group_barline {
            w.elem(3, "group-barline", barline);
        }
        if let Some(name) = &g.group_name {
            w.elem(3, "group-name", name);
        }
        if let Some(abbr) = &g.group_abbreviation {
            w.elem(3, "group-abbreviation", abbr);
        }
        w.line(2, "</part-group>");
    } else {
        w.line(
            2,
            &format!("<part-group type=\"stop\" number=\"{}\"/>", g.number),
        );
    }
}

fn write_measure(
    w: &mut W,
    score: &Score,
    part: &Part,
    measure: &Measure,
    is_first: bool,
    divisions: u32,
) {
    let mut attrs = format!("number=\"{}\"", escape_attr(measure.number()));
    if let Some(width) = measure.width() {
        attrs.push_str(&format!(" width=\"{width}\""));
    }
    if let Some(imp) = measure.implicit() {
        attrs.push_str(&format!(" implicit=\"{}\"", if imp { "yes" } else { "no" }));
    }
    w.line(2, &format!("<measure {attrs}>"));

    if let Some(bl) = measure.left_barline() {
        write_barline(w, bl, true);
    }

    write_attributes(w, score, part, measure, is_first, divisions);
    write_directions(w, score, measure, divisions);

    // 音符は (staff, voice) の声部ストリームごとに backup で切り替える。
    let notes = score.notes_in_measure(measure.id());
    // ストリームへ分割する（notes_in_measure は staff/voice/offset 順）。
    let mut streams: Vec<Vec<&ScoreNote>> = Vec::new();
    for n in &notes {
        let same_stream = streams.last().is_some_and(|last| {
            last.first()
                .is_some_and(|first| first.staff() == n.staff() && first.voice() == n.voice())
        });
        if same_stream {
            streams.last_mut().expect("checked above").push(n);
        } else {
            streams.push(vec![n]);
        }
    }

    let measure_duration = score.measure_duration_ticks(measure.index());
    let is_full_bar_rest = |n: &ScoreNote| -> bool {
        if !n.is_rest() || n.is_chord_tone() || n.offset_ticks() != 0 {
            return false;
        }
        if n.note_type() != Some(kss_score_model::NoteType::Whole) {
            return false;
        }
        if measure_duration <= 0 || n.duration_ticks() < measure_duration {
            return false;
        }
        // 同じスタッフに他の音符・休符が無い全休符だけを小節休符として書き出す。
        !score
            .notes_in_measure(measure.id())
            .iter()
            .any(|o| o.staff() == n.staff() && o.id() != n.id())
    };

    let mut prev_stream_end: i64 = 0;
    for (si, stream) in streams.iter().enumerate() {
        if si > 0 && prev_stream_end > 0 {
            w.line(3, "<backup>");
            w.elem(
                4,
                "duration",
                &units(prev_stream_end, divisions).to_string(),
            );
            w.line(3, "</backup>");
        }
        let mut stream_cursor: i64 = 0;
        for n in stream {
            if !n.is_chord_tone() && n.offset_ticks() > stream_cursor {
                let gap = n.offset_ticks() - stream_cursor;
                w.line(3, "<forward>");
                w.elem(4, "duration", &units(gap, divisions).to_string());
                if n.voice() != 1 {
                    w.elem(4, "voice", &n.voice().to_string());
                }
                if part.staff_count() > 1 {
                    w.elem(4, "staff", &n.staff().to_string());
                }
                w.line(3, "</forward>");
                stream_cursor = n.offset_ticks();
            }
            write_note(w, score, part, n, divisions, is_full_bar_rest(n));
            if !n.is_chord_tone() {
                stream_cursor = stream_cursor.max(n.offset_ticks() + n.duration_ticks());
            }
        }
        prev_stream_end = stream_cursor;
    }

    if let Some(bl) = measure.right_barline() {
        write_barline(w, bl, false);
    }
    w.line(2, "</measure>");
}

fn write_barline(w: &mut W, bl: &kss_score_model::Barline, _left: bool) {
    let loc = bl.location.clone().unwrap_or_else(|| {
        if _left {
            "left".to_string()
        } else {
            "right".to_string()
        }
    });
    // 既定位置（左小節線以外）では location を省略するか、明示してもよい。
    // 往復安定化のため、location が保持されていた場合は常に書き出す。
    w.line(3, &format!("<barline location=\"{}\">", escape_attr(&loc)));
    w.elem(4, "bar-style", bl.kind.as_str());
    if let Some(rep) = &bl.repeat {
        let dir = match rep.direction {
            kss_score_model::RepeatDirection::Backward => "backward",
            kss_score_model::RepeatDirection::Forward => "forward",
        };
        let times = rep
            .times
            .map(|t| format!(" times=\"{t}\""))
            .unwrap_or_default();
        w.line(4, &format!("<repeat direction=\"{dir}\"{times}/>"));
    }
    w.line(3, "</barline>");
}

fn write_attributes(
    w: &mut W,
    _score: &Score,
    part: &Part,
    measure: &Measure,
    is_first: bool,
    divisions: u32,
) {
    let entries = _score.attributes_in_measure(measure.id());
    let need_block = is_first
        || entries.iter().any(|a| {
            a.divisions().is_some()
                || a.key().is_some()
                || a.time().is_some()
                || !a.clefs().is_empty()
                || a.staves().is_some()
        });
    if !need_block {
        return;
    }
    let multi_staff = part.staff_count() > 1;
    w.line(3, "<attributes>");
    if is_first || entries.iter().any(|a| a.divisions().is_some()) {
        w.elem(4, "divisions", &divisions.to_string());
    }
    // staves
    let staves_val = entries.iter().find_map(|a| a.staves()).or_else(|| {
        if is_first && multi_staff {
            Some(part.staff_count())
        } else {
            None
        }
    });
    // key / time は <staves> の前に置く（DTD順: divisions, key*, time*, staves?, clef*）。
    // 全段で同一の調号・拍子は番号なしで1回だけ書き（MusicXML では全段適用が既定）、
    // 異なる場合はスタッフ番号つきで書き分ける。
    {
        let key_entries: Vec<(u32, kss_score_model::KeySignature)> = entries
            .iter()
            .filter_map(|a| a.key().map(|k| (a.staff(), k.clone())))
            .collect();
        let mut distinct_keys: Vec<kss_score_model::KeySignature> = Vec::new();
        for (_, k) in &key_entries {
            if !distinct_keys.contains(k) {
                distinct_keys.push(k.clone());
            }
        }
        if distinct_keys.len() == 1 {
            let (staff0, key) = &key_entries[0];
            let num = if multi_staff && *staff0 != 1 {
                format!(" number=\"{}\"", staff0)
            } else {
                String::new()
            };
            w.line(4, &format!("<key{num}>"));
            w.elem(5, "fifths", &key.fifths.to_string());
            if let Some(mode) = &key.mode {
                w.elem(5, "mode", mode.as_str());
            }
            w.line(4, "</key>");
        } else {
            for (staff, key) in &key_entries {
                let num = if multi_staff {
                    format!(" number=\"{}\"", staff)
                } else {
                    String::new()
                };
                w.line(4, &format!("<key{num}>"));
                w.elem(5, "fifths", &key.fifths.to_string());
                if let Some(mode) = &key.mode {
                    w.elem(5, "mode", mode.as_str());
                }
                w.line(4, "</key>");
            }
        }
        let time_entries: Vec<(u32, kss_core::TimeSignature)> = entries
            .iter()
            .filter_map(|a| a.time().map(|ts| (a.staff(), ts)))
            .collect();
        let mut distinct_times: Vec<kss_core::TimeSignature> = Vec::new();
        for (_, ts) in &time_entries {
            if !distinct_times.contains(ts) {
                distinct_times.push(*ts);
            }
        }
        let emit_time = |w: &mut W, staff: u32, ts: kss_core::TimeSignature| {
            let num = if multi_staff && (distinct_times.len() > 1 || staff != 1) {
                format!(" number=\"{}\"", staff)
            } else {
                String::new()
            };
            w.line(4, &format!("<time{num}>"));
            w.elem(5, "beats", &ts.beats_per_bar().to_string());
            w.elem(5, "beat-unit", &ts.beat_unit().to_string());
            w.line(4, "</time>");
            let _ = staff;
        };
        if distinct_times.len() == 1 {
            emit_time(w, time_entries[0].0, time_entries[0].1);
        } else {
            for (staff, ts) in &time_entries {
                emit_time(w, *staff, *ts);
            }
        }
    }
    if let Some(st) = staves_val {
        w.elem(4, "staves", &st.to_string());
    }
    for a in &entries {
        for clef in a.clefs() {
            let num = if multi_staff {
                format!(" number=\"{}\"", a.staff())
            } else {
                String::new()
            };
            w.line(4, &format!("<clef{num}>"));
            w.elem(5, "sign", &clef.sign);
            if let Some(line) = clef.line {
                w.elem(5, "line", &line.to_string());
            }
            if clef.clef_octave_change != 0 {
                w.elem(
                    5,
                    "clef-octave-change",
                    &clef.clef_octave_change.to_string(),
                );
            }
            w.line(4, "</clef>");
        }
    }
    w.line(3, "</attributes>");
}

fn write_directions(w: &mut W, score: &Score, measure: &Measure, divisions: u32) {
    for d in score.directions_in_measure(measure.id()) {
        let placement = match d.kind() {
            DirectionKind::Dynamics(_) | DirectionKind::Wedge { .. } => "below",
            _ => "above",
        };
        w.line(3, &format!("<direction placement=\"{placement}\">"));
        match d.kind() {
            DirectionKind::Dynamics(dyn_) => {
                w.line(4, "<direction-type>");
                w.line(5, "<dynamics>");
                w.empty(6, dyn_.as_str());
                w.line(5, "</dynamics>");
                w.line(4, "</direction-type>");
            }
            DirectionKind::Wedge { wedge_type, spread } => {
                let spread_attr = spread
                    .map(|s| format!(" spread=\"{s}\""))
                    .unwrap_or_default();
                w.line(4, "<direction-type>");
                w.line(
                    5,
                    &format!(
                        "<wedge type=\"{}\"{}/>",
                        escape_attr(wedge_type),
                        spread_attr
                    ),
                );
                w.line(4, "</direction-type>");
            }
            DirectionKind::Words(text) => {
                w.line(4, "<direction-type>");
                // テキストはそのまま（前後空白を含む場合は保持される）。
                w.line(5, &format!("<words>{}</words>", escape_text(text)));
                w.line(4, "</direction-type>");
            }
            DirectionKind::Rehearsal(text) => {
                w.line(4, "<direction-type>");
                w.line(5, &format!("<rehearsal>{}</rehearsal>", escape_text(text)));
                w.line(4, "</direction-type>");
            }
            DirectionKind::Metronome {
                beat_unit,
                dots,
                per_minute_micro,
            } => {
                w.line(4, "<direction-type>");
                w.line(5, "<metronome>");
                w.elem(6, "beat-unit", beat_unit);
                for _ in 0..*dots {
                    w.empty(6, "beat-unit-dot");
                }
                w.elem(6, "per-minute", &fmt_micro(*per_minute_micro));
                w.line(5, "</metronome>");
                w.line(4, "</direction-type>");
            }
        }
        if d.offset_ticks() > 0 {
            w.elem(4, "offset", &units(d.offset_ticks(), divisions).to_string());
        }
        if d.staff() != 1 {
            w.elem(4, "staff", &d.staff().to_string());
        }
        #[allow(clippy::collapsible_if)]
        if let DirectionKind::Metronome { .. } = d.kind() {
            if let Some(bpm) = d.kind().tempo_micro_bpm() {
                let t = fmt_micro(bpm.micro());
                w.line(4, &format!("<sound tempo=\"{t}\"/>"));
            }
        }
        w.line(3, "</direction>");
    }
}

fn write_note(
    w: &mut W,
    _score: &Score,
    part: &Part,
    n: &ScoreNote,
    divisions: u32,
    full_bar_rest: bool,
) {
    w.line(3, "<note>");
    if n.is_chord_tone() {
        w.empty(4, "chord");
    }
    match n.kind() {
        kss_score_model::ScoreElementKind::Rest => {
            if full_bar_rest || n.note_type().is_none() {
                w.line(4, "<rest measure=\"yes\"/>");
            } else {
                w.empty(4, "rest");
            }
        }
        kss_score_model::ScoreElementKind::Note {
            step,
            alter_centi,
            octave,
            ..
        } => {
            w.line(4, "<pitch>");
            w.elem(5, "step", step.as_str());
            if alter_centi != 0 {
                // 半音単位へ（例: -100 → -1、50 → 0.5）。
                let text = if alter_centi % 100 == 0 {
                    format!("{}", alter_centi / 100)
                } else {
                    let s = format!("{:.2}", alter_centi as f64 / 100.0);
                    s.trim_end_matches('0').trim_end_matches('.').to_string()
                };
                w.elem(5, "alter", &text);
            }
            w.elem(5, "octave", &octave.to_string());
            w.line(4, "</pitch>");
        }
    }
    w.elem(
        4,
        "duration",
        &units(n.duration_ticks(), divisions).to_string(),
    );
    if n.tie_stop() {
        w.line(4, "<tie type=\"stop\"/>");
    }
    if n.tie_start() {
        w.line(4, "<tie type=\"start\"/>");
    }
    w.elem(4, "voice", &n.voice().to_string());
    if let Some(ty) = n.note_type() {
        w.elem(4, "type", ty.as_str());
    }
    for _ in 0..n.dots() {
        w.empty(4, "dot");
    }
    if let kss_score_model::ScoreElementKind::Note {
        accidental: Some(acc),
        ..
    } = n.kind()
    {
        w.elem(4, "accidental", acc.as_str());
    }
    if let Some(tm) = n.time_modification() {
        w.line(4, "<time-modification>");
        w.elem(5, "actual-notes", &tm.actual_notes.to_string());
        w.elem(5, "normal-notes", &tm.normal_notes.to_string());
        w.line(4, "</time-modification>");
    }
    if let Some(stem) = n.stem() {
        w.elem(4, "stem", stem.as_str());
    }
    if part.staff_count() > 1 {
        w.elem(4, "staff", &n.staff().to_string());
    }
    for beam in n.beams() {
        let num = if beam.number != 1 {
            format!(" number=\"{}\"", beam.number)
        } else {
            String::new()
        };
        w.line(4, &format!("<beam{num}>{}</beam>", beam.kind.as_str()));
    }
    // notations
    let has_notations = n.tie_start()
        || n.tie_stop()
        || !n.slurs().is_empty()
        || !n.articulations().is_empty()
        || !n.tuplet_marks().is_empty();
    if has_notations {
        w.line(4, "<notations>");
        if n.tie_stop() {
            w.line(5, "<tied type=\"stop\"/>");
        }
        if n.tie_start() {
            w.line(5, "<tied type=\"start\"/>");
        }
        for slur in n.slurs() {
            let kind = match slur.kind {
                kss_score_model::SlurKind::Start => "start",
                kss_score_model::SlurKind::Stop => "stop",
                kss_score_model::SlurKind::Continue => "continue",
            };
            let num = if slur.number != 1 {
                format!(" number=\"{}\"", slur.number)
            } else {
                String::new()
            };
            w.line(5, &format!("<slur type=\"{kind}\"{num}/>"));
        }
        if !n.articulations().is_empty() {
            w.line(5, "<articulations>");
            for a in n.articulations() {
                w.empty(6, a.as_str());
            }
            w.line(5, "</articulations>");
        }
        for tup in n.tuplet_marks() {
            let kind = match tup.kind {
                kss_score_model::TupletKind::Start => "start",
                kss_score_model::TupletKind::Stop => "stop",
                kss_score_model::TupletKind::Continue => "continue",
            };
            let mut attrs = format!(" type=\"{kind}\"");
            if tup.number != 1 {
                attrs.push_str(&format!(" number=\"{}\"", tup.number));
            }
            if let Some(b) = tup.bracket {
                attrs.push_str(&format!(" bracket=\"{}\"", if b { "yes" } else { "no" }));
            }
            if let Some(sn) = &tup.show_number {
                attrs.push_str(&format!(" show-number=\"{}\"", escape_attr(sn)));
            }
            if tup.actual_notes.is_some() || tup.normal_notes.is_some() {
                w.line(5, &format!("<tuplet{attrs}>"));
                if let Some(a) = tup.actual_notes {
                    w.line(6, "<tuplet-actual>");
                    w.elem(7, "tuplet-number", &a.to_string());
                    w.line(6, "</tuplet-actual>");
                }
                if let Some(nn) = tup.normal_notes {
                    w.line(6, "<tuplet-normal>");
                    w.elem(7, "tuplet-number", &nn.to_string());
                    w.line(6, "</tuplet-normal>");
                }
                w.line(5, "</tuplet>");
            } else {
                w.line(5, &format!("<tuplet{attrs}/>"));
            }
        }
        w.line(4, "</notations>");
    }
    for lyric in n.lyrics() {
        let num_attr = lyric
            .number
            .as_ref()
            .map(|n| format!(" number=\"{}\"", escape_attr(n)))
            .unwrap_or_default();
        w.line(4, &format!("<lyric{num_attr}>"));
        if let Some(syl) = &lyric.syllabic {
            w.elem(5, "syllabic", syl);
        }
        w.elem(5, "text", &lyric.text);
        w.line(4, "</lyric>");
    }
    w.line(3, "</note>");
}
