//! 譜面のプロジェクト JSON（版付き）。
//!
//! 形式: `{format:"kss-score", version:1, ...}`。パート／小節／音符／指示／
//! スタッフ属性を安定 ID と版つきで保持する。読込時は構築用コンストラクタの
//! 検証と [`Score::from_collections`] の参照整合性検証をすべて通すため、
//! 不正な JSON では譜面が構築されない（呼び出し側の現在譜面は保持される）。

use serde_json::{Value, json};

use kss_core::{MicroBpm, SampleRate, TempoEvent, TempoMap, TickPos, TimeSignature};

use crate::error::{Result, ScoreError};
use crate::model::{
    Accidental, Articulation, Barline, BarlineKind, BeamKind, BeamMark, Clef, Direction,
    DirectionId, DirectionKind, Dynamic, KeyMode, KeySignature, Lyric, Measure, MeasureId,
    NoteType, Part, PartGroup, PartId, Repeat, RepeatDirection, Score, ScoreElementKind, ScoreNote,
    ScoreNoteId, ScoreNoteInit, SlurKind, SlurMark, StaffAttributes, StaffAttributesId, Stem, Step,
    TimeModification, TupletKind, TupletMark,
};

/// 譜面 JSON の形式名。
pub const SCORE_PROJECT_FORMAT: &str = "kss-score";
/// 譜面 JSON の版。
pub const SCORE_PROJECT_VERSION: u64 = 1;

fn invalid(ctx: &str, msg: impl std::fmt::Display) -> ScoreError {
    ScoreError::InvalidInput(format!("{ctx}: {msg}"))
}

type Map<'a> = &'a serde_json::Map<String, Value>;

fn req_obj<'a>(v: &'a Value, ctx: &str) -> Result<Map<'a>> {
    v.as_object()
        .ok_or_else(|| invalid(ctx, "expected JSON object"))
}

fn req<'a>(obj: Map<'a>, key: &str, ctx: &str) -> Result<&'a Value> {
    obj.get(key)
        .ok_or_else(|| invalid(ctx, format!("missing field {key:?}")))
}

fn req_str(v: &Value, ctx: &str) -> Result<String> {
    v.as_str()
        .map(str::to_string)
        .ok_or_else(|| invalid(ctx, "expected string"))
}

fn req_i64(v: &Value, ctx: &str) -> Result<i64> {
    v.as_i64().ok_or_else(|| invalid(ctx, "expected integer"))
}

fn req_u64(v: &Value, ctx: &str) -> Result<u64> {
    let n = req_i64(v, ctx)?;
    u64::try_from(n).map_err(|_| invalid(ctx, format!("expected non-negative integer, got {n}")))
}

fn req_u32(v: &Value, ctx: &str) -> Result<u32> {
    u32::try_from(req_u64(v, ctx)?).map_err(|_| invalid(ctx, "u32 out of range"))
}

fn req_bool(v: &Value, ctx: &str) -> Result<bool> {
    v.as_bool().ok_or_else(|| invalid(ctx, "expected boolean"))
}

fn req_f64(v: &Value, ctx: &str) -> Result<f64> {
    let f = v.as_f64().ok_or_else(|| invalid(ctx, "expected number"))?;
    if !f.is_finite() {
        return Err(invalid(ctx, format!("expected finite number, got {f}")));
    }
    Ok(f)
}

fn opt_str(v: &Value, ctx: &str) -> Result<Option<String>> {
    if v.is_null() {
        Ok(None)
    } else {
        Ok(Some(req_str(v, ctx)?))
    }
}

fn opt_i32(v: &Value, ctx: &str) -> Result<Option<i32>> {
    if v.is_null() {
        Ok(None)
    } else {
        i32::try_from(req_i64(v, ctx)?)
            .map(Some)
            .map_err(|_| invalid(ctx, "i32 out of range"))
    }
}

fn opt_f64(v: &Value, ctx: &str) -> Result<Option<f64>> {
    if v.is_null() {
        Ok(None)
    } else {
        Ok(Some(req_f64(v, ctx)?))
    }
}

fn opt_bool(v: &Value, ctx: &str) -> Result<Option<bool>> {
    if v.is_null() {
        Ok(None)
    } else {
        Ok(Some(req_bool(v, ctx)?))
    }
}

fn req_array<'a>(v: &'a Value, ctx: &str) -> Result<&'a Vec<Value>> {
    v.as_array().ok_or_else(|| invalid(ctx, "expected array"))
}

fn id<T>(v: &Value, ctx: &str, f: impl Fn(u64) -> T) -> Result<T> {
    Ok(f(req_u64(v, ctx)?))
}

fn tempo_to_json(map: &TempoMap) -> Value {
    json!({
        "sample_rate": map.sample_rate().get(),
        "events": map.events().iter().map(|e| json!({
            "tick": e.tick.get(),
            "micro_bpm": e.bpm.micro(),
        })).collect::<Vec<_>>(),
    })
}

fn tempo_from_json(v: &Value, ctx: &str) -> Result<TempoMap> {
    let obj = req_obj(v, ctx)?;
    let sample_rate = SampleRate::new(req_u64(req(obj, "sample_rate", ctx)?, ctx)? as u32)
        .map_err(|e| invalid(ctx, e))?;
    let mut events = Vec::new();
    for e in req_array(req(obj, "events", ctx)?, ctx)? {
        let eo = req_obj(e, "tempo event")?;
        events.push(TempoEvent {
            tick: TickPos(req_i64(req(eo, "tick", "tempo event")?, "tempo event")?),
            bpm: MicroBpm::new(req_i64(
                req(eo, "micro_bpm", "tempo event")?,
                "tempo event",
            )?)
            .map_err(|e| invalid(ctx, e))?,
        });
    }
    TempoMap::from_events(sample_rate, events).map_err(|e| invalid(ctx, e))
}

fn barline_to_json(b: &Barline) -> Value {
    json!({
        "kind": b.kind.as_str(),
        "location": b.location,
        "repeat": b.repeat.as_ref().map(|r| json!({
            "direction": match r.direction {
                RepeatDirection::Backward => "backward",
                RepeatDirection::Forward => "forward",
            },
            "times": r.times,
        })),
    })
}

fn barline_from_json(v: &Value, ctx: &str) -> Result<Option<Barline>> {
    if v.is_null() {
        return Ok(None);
    }
    let obj = req_obj(v, ctx)?;
    let kind_str = req_str(req(obj, "kind", ctx)?, ctx)?;
    let kind = BarlineKind::from_str(&kind_str)
        .ok_or_else(|| invalid(ctx, format!("unknown barline kind {kind_str:?}")))?;
    let location = opt_str(req(obj, "location", ctx)?, ctx)?;
    let repeat_v = req(obj, "repeat", ctx)?;
    let repeat = if repeat_v.is_null() {
        None
    } else {
        let ro = req_obj(repeat_v, ctx)?;
        let dir_str = req_str(req(ro, "direction", ctx)?, ctx)?;
        let direction = match dir_str.as_str() {
            "backward" => RepeatDirection::Backward,
            "forward" => RepeatDirection::Forward,
            other => return Err(invalid(ctx, format!("unknown repeat direction {other:?}"))),
        };
        let times = if req(ro, "times", ctx)?.is_null() {
            None
        } else {
            Some(req_u32(req(ro, "times", ctx)?, ctx)?)
        };
        Some(Repeat { direction, times })
    };
    Ok(Some(Barline {
        kind,
        location,
        repeat,
    }))
}

fn articulation_to_json(a: &Articulation) -> Value {
    match a {
        Articulation::Other(s) => json!({"type": "other", "value": s}),
        other => json!({"type": other.as_str()}),
    }
}

fn articulation_from_json(v: &Value, ctx: &str) -> Result<Articulation> {
    let obj = req_obj(v, ctx)?;
    let t = req_str(req(obj, "type", ctx)?, ctx)?;
    if t == "other" {
        Ok(Articulation::Other(req_str(req(obj, "value", ctx)?, ctx)?))
    } else {
        Ok(Articulation::from_str(&t))
    }
}

fn dynamic_to_json(d: &Dynamic) -> Value {
    match d {
        Dynamic::Other(s) => json!({"type": "other", "value": s}),
        other => json!({"type": other.as_str()}),
    }
}

fn dynamic_from_json(v: &Value, ctx: &str) -> Result<Dynamic> {
    let obj = req_obj(v, ctx)?;
    let t = req_str(req(obj, "type", ctx)?, ctx)?;
    if t == "other" {
        Ok(Dynamic::Other(req_str(req(obj, "value", ctx)?, ctx)?))
    } else {
        Ok(Dynamic::from_str(&t))
    }
}

fn key_mode_to_json(m: &KeyMode) -> String {
    m.as_str().to_string()
}

fn key_mode_from_json(s: &str) -> KeyMode {
    match s {
        "major" => KeyMode::Major,
        "minor" => KeyMode::Minor,
        "dorian" => KeyMode::Dorian,
        "phrygian" => KeyMode::Phrygian,
        "lydian" => KeyMode::Lydian,
        "mixolydian" => KeyMode::Mixolydian,
        "aeolian" => KeyMode::Aeolian,
        "ionian" => KeyMode::Ionian,
        "locrian" => KeyMode::Locrian,
        "none" => KeyMode::None,
        other => KeyMode::Other(other.to_string()),
    }
}

fn beam_kind_str(k: BeamKind) -> &'static str {
    k.as_str()
}

fn beam_kind_from(s: &str, ctx: &str) -> Result<BeamKind> {
    Ok(match s {
        "begin" => BeamKind::Begin,
        "continue" => BeamKind::Continue,
        "end" => BeamKind::End,
        "forward hook" => BeamKind::ForwardHook,
        "backward hook" => BeamKind::BackwardHook,
        other => return Err(invalid(ctx, format!("unknown beam kind {other:?}"))),
    })
}

fn slur_kind_str(k: SlurKind) -> &'static str {
    match k {
        SlurKind::Start => "start",
        SlurKind::Stop => "stop",
        SlurKind::Continue => "continue",
    }
}

fn slur_kind_from(s: &str, ctx: &str) -> Result<SlurKind> {
    Ok(match s {
        "start" => SlurKind::Start,
        "stop" => SlurKind::Stop,
        "continue" => SlurKind::Continue,
        other => return Err(invalid(ctx, format!("unknown slur kind {other:?}"))),
    })
}

fn tuplet_kind_str(k: TupletKind) -> &'static str {
    match k {
        TupletKind::Start => "start",
        TupletKind::Stop => "stop",
        TupletKind::Continue => "continue",
    }
}

fn tuplet_kind_from(s: &str, ctx: &str) -> Result<TupletKind> {
    Ok(match s {
        "start" => TupletKind::Start,
        "stop" => TupletKind::Stop,
        "continue" => TupletKind::Continue,
        other => return Err(invalid(ctx, format!("unknown tuplet kind {other:?}"))),
    })
}

fn accidental_from(s: &str, ctx: &str) -> Result<Accidental> {
    // 既知の臨時記号のみを受け付ける（未知文字列による黙った欠落を防ぐ）。
    Ok(match s {
        "sharp" => Accidental::Sharp,
        "natural" => Accidental::Natural,
        "flat" => Accidental::Flat,
        "double-sharp" => Accidental::DoubleSharp,
        "sharp-sharp" => Accidental::SharpSharp,
        "flat-flat" => Accidental::FlatFlat,
        "natural-sharp" => Accidental::NaturalSharp,
        "natural-flat" => Accidental::NaturalFlat,
        "quarter-flat" => Accidental::QuarterFlat,
        "quarter-sharp" => Accidental::QuarterSharp,
        "three-quarters-flat" => Accidental::ThreeQuartersFlat,
        "three-quarters-sharp" => Accidental::ThreeQuartersSharp,
        "sharp-down" => Accidental::SharpDown,
        "sharp-up" => Accidental::SharpUp,
        "natural-down" => Accidental::NaturalDown,
        "natural-up" => Accidental::NaturalUp,
        "flat-down" => Accidental::FlatDown,
        "flat-up" => Accidental::FlatUp,
        "triple-sharp" => Accidental::TripleSharp,
        "triple-flat" => Accidental::TripleFlat,
        other => return Err(invalid(ctx, format!("unknown accidental {other:?}"))),
    })
}

/// 譜面をプロジェクト JSON 値へ変換する。
pub fn score_to_json(score: &Score) -> Value {
    json!({
        "format": SCORE_PROJECT_FORMAT,
        "version": SCORE_PROJECT_VERSION,
        "title": score.title(),
        "revision": score.revision(),
        "divisions": score.divisions(),
        "tempo_map": tempo_to_json(score.tempo_map()),
        "parts": score.parts().map(|p| json!({
            "id": p.id().as_u64(),
            "xml_id": p.xml_id(),
            "name": p.name(),
            "abbreviation": p.abbreviation(),
            "instrument_name": p.instrument_name(),
            "staff_count": p.staff_count(),
            "version": p.version(),
        })).collect::<Vec<_>>(),
        "part_order": score.part_order().iter().map(|p| p.as_u64()).collect::<Vec<_>>(),
        "part_groups": score.part_groups().iter().map(|g| json!({
            "number": g.number,
            "group_symbol": g.group_symbol,
            "group_barline": g.group_barline,
            "group_name": g.group_name,
            "group_abbreviation": g.group_abbreviation,
            "start_part": g.start_part,
            "end_part": g.end_part,
        })).collect::<Vec<_>>(),
        "measures": score.measures().map(|m| json!({
            "id": m.id().as_u64(),
            "part_id": m.part_id().as_u64(),
            "index": m.index(),
            "number": m.number(),
            "width": m.width(),
            "implicit": m.implicit(),
            "left_barline": m.left_barline().map(barline_to_json),
            "right_barline": m.right_barline().map(barline_to_json),
            "version": m.version(),
        })).collect::<Vec<_>>(),
        "notes": score.notes().map(|n| {
            let kind = match n.kind() {
                ScoreElementKind::Rest => json!({"type": "rest"}),
                ScoreElementKind::Note { step, alter_centi, octave, accidental } => json!({
                    "type": "note",
                    "step": step.as_str(),
                    "alter_centi": alter_centi,
                    "octave": octave,
                    "accidental": accidental.map(|a| a.as_str()),
                }),
            };
            json!({
                "id": n.id().as_u64(),
                "measure_id": n.measure_id().as_u64(),
                "staff": n.staff(),
                "voice": n.voice(),
                "offset_ticks": n.offset_ticks(),
                "duration_ticks": n.duration_ticks(),
                "is_chord_tone": n.is_chord_tone(),
                "kind": kind,
                "note_type": n.note_type().map(|t| t.as_str()),
                "dots": n.dots(),
                "time_modification": n.time_modification().map(|tm| json!({
                    "actual_notes": tm.actual_notes,
                    "normal_notes": tm.normal_notes,
                })),
                "tuplet_marks": n.tuplet_marks().iter().map(|t| json!({
                    "kind": tuplet_kind_str(t.kind),
                    "number": t.number,
                    "bracket": t.bracket,
                    "show_number": t.show_number,
                    "actual_notes": t.actual_notes,
                    "normal_notes": t.normal_notes,
                })).collect::<Vec<_>>(),
                "tie_start": n.tie_start(),
                "tie_stop": n.tie_stop(),
                "beams": n.beams().iter().map(|b| json!({
                    "number": b.number,
                    "kind": beam_kind_str(b.kind),
                })).collect::<Vec<_>>(),
                "slurs": n.slurs().iter().map(|s| json!({
                    "number": s.number,
                    "kind": slur_kind_str(s.kind),
                })).collect::<Vec<_>>(),
                "articulations": n.articulations().iter().map(articulation_to_json).collect::<Vec<_>>(),
                "lyrics": n.lyrics().iter().map(|l| json!({
                    "number": l.number,
                    "syllabic": l.syllabic,
                    "text": l.text,
                })).collect::<Vec<_>>(),
                "stem": n.stem().map(|s| s.as_str()),
                "version": n.version(),
            })
        }).collect::<Vec<_>>(),
        "directions": score.directions().map(|d| {
            let kind = match d.kind() {
                DirectionKind::Dynamics(dyn_) => json!({"type": "dynamics", "value": dynamic_to_json(dyn_)}),
                DirectionKind::Wedge { wedge_type, spread } => json!({
                    "type": "wedge", "wedge_type": wedge_type, "spread": spread,
                }),
                DirectionKind::Words(s) => json!({"type": "words", "value": s}),
                DirectionKind::Rehearsal(s) => json!({"type": "rehearsal", "value": s}),
                DirectionKind::Metronome { beat_unit, dots, per_minute_micro } => json!({
                    "type": "metronome",
                    "beat_unit": beat_unit,
                    "dots": dots,
                    "per_minute_micro": per_minute_micro,
                }),
            };
            json!({
                "id": d.id().as_u64(),
                "measure_id": d.measure_id().as_u64(),
                "staff": d.staff(),
                "offset_ticks": d.offset_ticks(),
                "kind": kind,
                "version": d.version(),
            })
        }).collect::<Vec<_>>(),
        "attributes": score.all_attributes().map(|a| json!({
            "id": a.id().as_u64(),
            "measure_id": a.measure_id().as_u64(),
            "staff": a.staff(),
            "divisions": a.divisions(),
            "key": a.key().map(|k| json!({
                "fifths": k.fifths,
                "mode": k.mode.as_ref().map(key_mode_to_json),
            })),
            "time": a.time().map(|t| json!({
                "beats_per_bar": t.beats_per_bar(),
                "beat_unit": t.beat_unit(),
            })),
            "clefs": a.clefs().iter().map(|c| json!({
                "sign": c.sign,
                "line": c.line,
                "clef_octave_change": c.clef_octave_change,
            })).collect::<Vec<_>>(),
            "staves": a.staves(),
            "version": a.version(),
        })).collect::<Vec<_>>(),
    })
}

/// プロジェクト JSON 値から譜面を構築する。参照整合性に失敗すれば構築されない。
pub fn score_from_json(v: &Value) -> Result<Score> {
    let ctx = "project score";
    let obj = req_obj(v, ctx)?;
    if req_str(req(obj, "format", ctx)?, ctx)? != SCORE_PROJECT_FORMAT {
        return Err(invalid(ctx, "format is not kss-score"));
    }
    let version = req_u64(req(obj, "version", ctx)?, ctx)?;
    if version != SCORE_PROJECT_VERSION {
        return Err(invalid(
            ctx,
            format!("unsupported version {version} (expected {SCORE_PROJECT_VERSION})"),
        ));
    }
    let title = req_str(req(obj, "title", ctx)?, ctx)?;
    let revision = req_u64(req(obj, "revision", ctx)?, ctx)?;
    let divisions = req_u32(req(obj, "divisions", ctx)?, ctx)?;
    let tempo_map = tempo_from_json(req(obj, "tempo_map", ctx)?, ctx)?;

    let mut parts = Vec::new();
    for p in req_array(req(obj, "parts", ctx)?, ctx)? {
        let pc = "part";
        let po = req_obj(p, pc)?;
        let mut part = Part::new(
            id(req(po, "id", pc)?, pc, PartId)?,
            req_str(req(po, "xml_id", pc)?, pc)?,
            req_str(req(po, "name", pc)?, pc)?,
            opt_str(req(po, "abbreviation", pc)?, pc)?,
            opt_str(req(po, "instrument_name", pc)?, pc)?,
            req_u32(req(po, "staff_count", pc)?, pc)?,
        )?;
        part.set_version(req_u64(req(po, "version", pc)?, pc)?);
        parts.push(part);
    }

    let mut part_groups = Vec::new();
    if let Some(groups_v) = obj.get("part_groups") {
        for g in req_array(groups_v, "part group")? {
            let gc = "part group";
            let go = req_obj(g, gc)?;
            part_groups.push(PartGroup {
                number: req_u32(req(go, "number", gc)?, gc)?,
                group_symbol: opt_str(req(go, "group_symbol", gc)?, gc)?,
                group_barline: opt_str(req(go, "group_barline", gc)?, gc)?,
                group_name: opt_str(req(go, "group_name", gc)?, gc)?,
                group_abbreviation: opt_str(req(go, "group_abbreviation", gc)?, gc)?,
                start_part: req_str(req(go, "start_part", gc)?, gc)?,
                end_part: req_str(req(go, "end_part", gc)?, gc)?,
            });
        }
    }

    let mut measures = Vec::new();
    for m in req_array(req(obj, "measures", ctx)?, ctx)? {
        let mc = "measure";
        let mo = req_obj(m, mc)?;
        let mut measure = Measure::new(
            id(req(mo, "id", mc)?, mc, MeasureId)?,
            id(req(mo, "part_id", mc)?, mc, PartId)?,
            req_u32(req(mo, "index", mc)?, mc)?,
            req_str(req(mo, "number", mc)?, mc)?,
            opt_f64(req(mo, "width", mc)?, mc)?,
            opt_bool(req(mo, "implicit", mc)?, mc)?,
        );
        measure.set_left_barline(barline_from_json(req(mo, "left_barline", mc)?, mc)?);
        measure.set_right_barline(barline_from_json(req(mo, "right_barline", mc)?, mc)?);
        measure.set_version(req_u64(req(mo, "version", mc)?, mc)?);
        measures.push(measure);
    }

    let mut notes = Vec::new();
    for n in req_array(req(obj, "notes", ctx)?, ctx)? {
        let nc = "score note";
        let no = req_obj(n, nc)?;
        let kind_obj = req_obj(req(no, "kind", nc)?, nc)?;
        let kind = match req_str(req(kind_obj, "type", nc)?, nc)?.as_str() {
            "rest" => ScoreElementKind::Rest,
            "note" => ScoreElementKind::Note {
                step: Step::from_str(&req_str(req(kind_obj, "step", nc)?, nc)?)
                    .map_err(|e| invalid(nc, e))?,
                alter_centi: i32::try_from(req_i64(req(kind_obj, "alter_centi", nc)?, nc)?)
                    .map_err(|_| invalid(nc, "alter_centi out of range"))?,
                octave: i32::try_from(req_i64(req(kind_obj, "octave", nc)?, nc)?)
                    .map_err(|_| invalid(nc, "octave out of range"))?,
                accidental: match opt_str(req(kind_obj, "accidental", nc)?, nc)? {
                    Some(s) => Some(accidental_from(&s, nc)?),
                    None => None,
                },
            },
            other => return Err(invalid(nc, format!("unknown note kind {other:?}"))),
        };
        let note_type = match opt_str(req(no, "note_type", nc)?, nc)? {
            Some(s) => Some(NoteType::from_str(&s).map_err(|e| invalid(nc, e))?),
            None => None,
        };
        let time_modification = {
            let tm = req(no, "time_modification", nc)?;
            if tm.is_null() {
                None
            } else {
                let tmo = req_obj(tm, nc)?;
                Some(TimeModification {
                    actual_notes: req_u32(req(tmo, "actual_notes", nc)?, nc)?,
                    normal_notes: req_u32(req(tmo, "normal_notes", nc)?, nc)?,
                })
            }
        };
        let mut tuplet_marks = Vec::new();
        for t in req_array(req(no, "tuplet_marks", nc)?, nc)? {
            let tc = "tuplet mark";
            let to = req_obj(t, tc)?;
            tuplet_marks.push(TupletMark {
                kind: tuplet_kind_from(&req_str(req(to, "kind", tc)?, tc)?, tc)?,
                number: req_u32(req(to, "number", tc)?, tc)?,
                bracket: opt_bool(req(to, "bracket", tc)?, tc)?,
                show_number: opt_str(req(to, "show_number", tc)?, tc)?,
                actual_notes: {
                    let a = req(to, "actual_notes", tc)?;
                    if a.is_null() {
                        None
                    } else {
                        Some(req_u32(a, tc)?)
                    }
                },
                normal_notes: {
                    let a = req(to, "normal_notes", tc)?;
                    if a.is_null() {
                        None
                    } else {
                        Some(req_u32(a, tc)?)
                    }
                },
            });
        }
        let mut beams = Vec::new();
        for b in req_array(req(no, "beams", nc)?, nc)? {
            let bc = "beam";
            let bo = req_obj(b, bc)?;
            beams.push(BeamMark {
                number: req_u32(req(bo, "number", bc)?, bc)?,
                kind: beam_kind_from(&req_str(req(bo, "kind", bc)?, bc)?, bc)?,
            });
        }
        let mut slurs = Vec::new();
        for s in req_array(req(no, "slurs", nc)?, nc)? {
            let sc = "slur";
            let so = req_obj(s, sc)?;
            slurs.push(SlurMark {
                number: req_u32(req(so, "number", sc)?, sc)?,
                kind: slur_kind_from(&req_str(req(so, "kind", sc)?, sc)?, sc)?,
            });
        }
        let mut articulations = Vec::new();
        for a in req_array(req(no, "articulations", nc)?, nc)? {
            articulations.push(articulation_from_json(a, nc)?);
        }
        let mut lyrics = Vec::new();
        for l in req_array(req(no, "lyrics", nc)?, nc)? {
            let lc = "lyric";
            let lo = req_obj(l, lc)?;
            lyrics.push(Lyric {
                number: opt_str(req(lo, "number", lc)?, lc)?,
                syllabic: opt_str(req(lo, "syllabic", lc)?, lc)?,
                text: req_str(req(lo, "text", lc)?, lc)?,
            });
        }
        let stem = match opt_str(req(no, "stem", nc)?, nc)? {
            Some(s) => {
                Some(Stem::from_str(&s).ok_or_else(|| invalid(nc, format!("unknown stem {s:?}")))?)
            }
            None => None,
        };
        let dots_u = req_u64(req(no, "dots", nc)?, nc)?;
        let dots = u8::try_from(dots_u).map_err(|_| invalid(nc, "dots out of range"))?;
        let mut note = ScoreNote::new(
            id(req(no, "id", nc)?, nc, ScoreNoteId)?,
            ScoreNoteInit {
                measure_id: Some(id(req(no, "measure_id", nc)?, nc, MeasureId)?),
                staff: req_u32(req(no, "staff", nc)?, nc)?,
                voice: req_u32(req(no, "voice", nc)?, nc)?,
                offset_ticks: req_i64(req(no, "offset_ticks", nc)?, nc)?,
                duration_ticks: req_i64(req(no, "duration_ticks", nc)?, nc)?,
                is_chord_tone: req_bool(req(no, "is_chord_tone", nc)?, nc)?,
                kind: Some(kind),
                note_type,
                dots,
                time_modification,
                tuplet_marks,
                tie_start: req_bool(req(no, "tie_start", nc)?, nc)?,
                tie_stop: req_bool(req(no, "tie_stop", nc)?, nc)?,
                beams,
                slurs,
                articulations,
                lyrics,
                stem,
            },
        )?;
        note.set_version(req_u64(req(no, "version", nc)?, nc)?);
        notes.push(note);
    }

    let mut directions = Vec::new();
    for d in req_array(req(obj, "directions", ctx)?, ctx)? {
        let dc = "direction";
        let do_ = req_obj(d, dc)?;
        let kind_obj = req_obj(req(do_, "kind", dc)?, dc)?;
        let kind = match req_str(req(kind_obj, "type", dc)?, dc)?.as_str() {
            "dynamics" => {
                DirectionKind::Dynamics(dynamic_from_json(req(kind_obj, "value", dc)?, dc)?)
            }
            "wedge" => DirectionKind::Wedge {
                wedge_type: req_str(req(kind_obj, "wedge_type", dc)?, dc)?,
                spread: opt_f64(req(kind_obj, "spread", dc)?, dc)?,
            },
            "words" => DirectionKind::Words(req_str(req(kind_obj, "value", dc)?, dc)?),
            "rehearsal" => DirectionKind::Rehearsal(req_str(req(kind_obj, "value", dc)?, dc)?),
            "metronome" => DirectionKind::Metronome {
                beat_unit: req_str(req(kind_obj, "beat_unit", dc)?, dc)?,
                dots: u8::try_from(req_u64(req(kind_obj, "dots", dc)?, dc)?)
                    .map_err(|_| invalid(dc, "dots out of range"))?,
                per_minute_micro: req_i64(req(kind_obj, "per_minute_micro", dc)?, dc)?,
            },
            other => return Err(invalid(dc, format!("unknown direction kind {other:?}"))),
        };
        let mut direction = Direction::new(
            id(req(do_, "id", dc)?, dc, DirectionId)?,
            id(req(do_, "measure_id", dc)?, dc, MeasureId)?,
            req_u32(req(do_, "staff", dc)?, dc)?,
            req_i64(req(do_, "offset_ticks", dc)?, dc)?,
            kind,
        )?;
        direction.set_version(req_u64(req(do_, "version", dc)?, dc)?);
        directions.push(direction);
    }

    let mut attributes = Vec::new();
    for a in req_array(req(obj, "attributes", ctx)?, ctx)? {
        let ac = "staff attributes";
        let ao = req_obj(a, ac)?;
        let key = {
            let kv = req(ao, "key", ac)?;
            if kv.is_null() {
                None
            } else {
                let ko = req_obj(kv, ac)?;
                let mode = opt_str(req(ko, "mode", ac)?, ac)?.map(|s| key_mode_from_json(&s));
                Some(KeySignature {
                    fifths: i32::try_from(req_i64(req(ko, "fifths", ac)?, ac)?)
                        .map_err(|_| invalid(ac, "fifths out of range"))?,
                    mode,
                })
            }
        };
        let time = {
            let tv = req(ao, "time", ac)?;
            if tv.is_null() {
                None
            } else {
                let to = req_obj(tv, ac)?;
                Some(
                    TimeSignature::new(
                        req_u32(req(to, "beats_per_bar", ac)?, ac)?,
                        req_u32(req(to, "beat_unit", ac)?, ac)?,
                    )
                    .map_err(ScoreError::Core)?,
                )
            }
        };
        let mut clefs = Vec::new();
        for c in req_array(req(ao, "clefs", ac)?, ac)? {
            let cc = "clef";
            let co = req_obj(c, cc)?;
            clefs.push(Clef {
                sign: req_str(req(co, "sign", cc)?, cc)?,
                line: opt_i32(req(co, "line", cc)?, cc)?,
                clef_octave_change: i32::try_from(req_i64(req(co, "clef_octave_change", cc)?, cc)?)
                    .map_err(|_| invalid(cc, "clef_octave_change out of range"))?,
            });
        }
        let divisions_v = req(ao, "divisions", ac)?;
        let divisions_a = if divisions_v.is_null() {
            None
        } else {
            Some(req_u32(divisions_v, ac)?)
        };
        let staves_v = req(ao, "staves", ac)?;
        let staves = if staves_v.is_null() {
            None
        } else {
            Some(req_u32(staves_v, ac)?)
        };
        let mut attrs = StaffAttributes::new(
            id(req(ao, "id", ac)?, ac, StaffAttributesId)?,
            id(req(ao, "measure_id", ac)?, ac, MeasureId)?,
            req_u32(req(ao, "staff", ac)?, ac)?,
            divisions_a,
            key,
            time,
            clefs,
            staves,
        )?;
        attrs.set_version(req_u64(req(ao, "version", ac)?, ac)?);
        attributes.push(attrs);
    }

    let mut score = Score::from_collections_with_part_groups(
        title,
        tempo_map,
        divisions,
        parts,
        measures,
        notes,
        directions,
        attributes,
        part_groups,
    )?;
    // part_order（任意フィールド）: 旧 JSON では parts 配列順が順序になる。
    if let Some(order_v) = obj.get("part_order") {
        let mut order = Vec::new();
        for v in req_array(order_v, "part order")? {
            order.push(id(v, "part order", PartId)?);
        }
        let mut sorted = order.clone();
        sorted.sort_by_key(|p| p.as_u64());
        let mut cur: Vec<PartId> = score.part_order().to_vec();
        cur.sort_by_key(|p| p.as_u64());
        if sorted != cur {
            return Err(invalid(ctx, "part_order is not a permutation of parts"));
        }
        score.set_part_order_raw(order);
    }
    score.set_revision_raw(revision);
    Ok(score)
}

/// 譜面をプロジェクト JSON 文字列へ変換する。
pub fn score_to_json_string(score: &Score) -> Result<String> {
    serde_json::to_string_pretty(&score_to_json(score)).map_err(|e| invalid("project score", e))
}

/// プロジェクト JSON 文字列から譜面を構築する。
pub fn score_from_json_str(s: &str) -> Result<Score> {
    let v: Value = serde_json::from_str(s)
        .map_err(|e| invalid("project score", format!("invalid JSON: {e}")))?;
    score_from_json(&v)
}
