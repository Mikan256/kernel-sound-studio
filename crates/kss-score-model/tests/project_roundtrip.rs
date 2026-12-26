//! プロジェクト JSON（kss-score-model）往復と検証の統合テスト。

use kss_core::{MicroBpm, PPQ, SampleRate, TickPos, TimeSignature};
use kss_score_model::project::{
    score_from_json, score_from_json_str, score_to_json, score_to_json_string,
};
use kss_score_model::*;
use serde_json::Value;

fn sr() -> SampleRate {
    SampleRate::new(48_000).unwrap()
}

fn bpm(v: f64) -> MicroBpm {
    MicroBpm::from_bpm_f64(v).unwrap()
}

fn kind(step: Step, octave: i32) -> ScoreElementKind {
    ScoreElementKind::Note {
        step,
        alter_centi: 0,
        octave,
        accidental: None,
    }
}

fn build() -> ScoreEditor {
    let score = Score::new("roundtrip", sr(), bpm(120.0));
    let mut ed = ScoreEditor::new(score);
    let pid = ed.score().alloc_part_id();
    ed.execute(ScoreCommand::AddPart(
        Part::new(
            pid,
            "P1",
            "Piano",
            Some("Pno.".into()),
            Some("Piano".into()),
            2,
        )
        .unwrap(),
    ))
    .unwrap();
    // 版を 2 へ上げる更新。
    ed.execute(ScoreCommand::UpdatePart(
        Part::new(
            pid,
            "P1",
            "Grand Piano",
            Some("Pno.".into()),
            Some("Piano".into()),
            2,
        )
        .unwrap(),
    ))
    .unwrap();

    let mid = ed.score().alloc_measure_id();
    let mut measure = Measure::new(mid, pid, 0, "1", Some(320.0), None);
    measure.set_right_barline(Some(Barline {
        kind: BarlineKind::LightHeavy,
        location: None,
        repeat: Some(Repeat {
            direction: RepeatDirection::Backward,
            times: Some(2),
        }),
    }));
    ed.execute(ScoreCommand::AddMeasure(measure)).unwrap();

    let aid = ed.score().alloc_attributes_id();
    ed.execute(ScoreCommand::AddAttributes(
        StaffAttributes::new(
            aid,
            mid,
            1,
            Some(PPQ as u32),
            Some(KeySignature {
                fifths: 1,
                mode: Some(KeyMode::Major),
            }),
            Some(TimeSignature::new(3, 4).unwrap()),
            vec![Clef {
                sign: "G".into(),
                line: Some(2),
                clef_octave_change: 0,
            }],
            Some(2),
        )
        .unwrap(),
    ))
    .unwrap();

    let mut init = ScoreNoteInit {
        measure_id: Some(mid),
        staff: 1,
        voice: 1,
        offset_ticks: 0,
        duration_ticks: PPQ,
        kind: Some(kind(Step::C, 4)),
        note_type: Some(NoteType::Quarter),
        tie_start: true,
        slurs: vec![SlurMark {
            number: 1,
            kind: SlurKind::Start,
        }],
        articulations: vec![Articulation::Staccato],
        lyrics: vec![Lyric {
            number: Some("1".into()),
            syllabic: Some("single".into()),
            text: "あ".into(),
        }],
        ..Default::default()
    };
    let nid = ed.score().alloc_note_id();
    ed.execute(ScoreCommand::AddNote(
        ScoreNote::new(nid, init.clone()).unwrap(),
    ))
    .unwrap();
    // 版 2 へ。
    init.kind = Some(kind(Step::D, 4));
    init.offset_ticks = PPQ;
    init.tie_stop = true;
    init.duration_ticks = PPQ / 2;
    init.note_type = Some(NoteType::Eighth);
    ed.execute(ScoreCommand::UpdateNote(ScoreNote::new(nid, init).unwrap()))
        .unwrap();

    let did = ed.score().alloc_direction_id();
    ed.execute(ScoreCommand::AddDirection(
        Direction::new(did, mid, 1, 0, DirectionKind::Dynamics(Dynamic::Mf)).unwrap(),
    ))
    .unwrap();

    let did2 = ed.score().alloc_direction_id();
    ed.execute(ScoreCommand::AddDirection(
        Direction::new(
            did2,
            mid,
            1,
            PPQ / 2,
            DirectionKind::Metronome {
                beat_unit: "quarter".into(),
                dots: 0,
                per_minute_micro: 90_000_000,
            },
        )
        .unwrap(),
    ))
    .unwrap();
    ed
}

#[test]
fn score_project_roundtrip_preserves_semantics_and_undo_works() {
    let ed = build();
    let original = ed.score();
    let text = score_to_json_string(original).unwrap();
    assert!(text.contains("\"kss-score\""));

    let loaded = score_from_json_str(&text).unwrap();
    assert_eq!(loaded.title(), original.title());
    assert_eq!(loaded.revision(), original.revision());
    assert_eq!(loaded.divisions(), original.divisions());
    assert_eq!(loaded.tempo_map().events(), original.tempo_map().events());
    assert_eq!(loaded.tempo_map().bpm_at_tick(TickPos(PPQ / 2)), bpm(90.0));

    let part = loaded.parts().next().unwrap();
    assert_eq!(
        (part.name(), part.staff_count(), part.version()),
        ("Grand Piano", 2, 2)
    );

    let measure = loaded.measures().next().unwrap();
    assert_eq!(measure.width(), Some(320.0));
    let barline = measure.right_barline().expect("right barline");
    assert_eq!(barline.kind, BarlineKind::LightHeavy);
    assert_eq!(
        barline.repeat,
        Some(Repeat {
            direction: RepeatDirection::Backward,
            times: Some(2),
        })
    );

    let attrs = loaded.all_attributes().next().unwrap();
    assert_eq!(attrs.key().unwrap().fifths, 1);
    assert_eq!(attrs.key().unwrap().mode, Some(KeyMode::Major));
    assert_eq!(attrs.time().unwrap().beats_per_bar(), 3);
    assert_eq!(attrs.time().unwrap().beat_unit(), 4);
    assert_eq!(attrs.clefs()[0].sign, "G");
    assert_eq!(attrs.divisions(), Some(PPQ as u32));

    let note = loaded.notes().next().unwrap();
    assert_eq!(note.midi_pitch(), Some(62));
    assert_eq!(note.version(), 2);
    assert!(note.tie_start());
    assert!(note.tie_stop());
    assert_eq!(note.lyrics()[0].text, "あ");
    assert_eq!(note.articulations(), &[Articulation::Staccato]);
    assert_eq!(note.slurs()[0].kind, SlurKind::Start);
    assert_eq!(note.note_type(), Some(NoteType::Eighth));

    let mut kinds: Vec<&DirectionKind> = loaded.directions().map(|d| d.kind()).collect();
    kinds.sort_by_key(|k| format!("{k:?}"));
    assert!(
        kinds
            .iter()
            .any(|k| matches!(k, DirectionKind::Dynamics(Dynamic::Mf)))
    );
    assert!(kinds.iter().any(|k| matches!(
        k,
        DirectionKind::Metronome {
            per_minute_micro: 90_000_000,
            ..
        }
    )));

    // 採番が衝突しない。
    let max_part = loaded.parts().map(|p| p.id().as_u64()).max().unwrap();
    assert!(loaded.alloc_part_id().as_u64() > max_part);

    // 読込後の編集＋Undo。
    let mut ed2 = ScoreEditor::new(loaded);
    assert!(!ed2.history().can_undo());
    ed2.execute(ScoreCommand::SetTitle("changed".into()))
        .unwrap();
    assert_eq!(ed2.score().title(), "changed");
    ed2.undo().unwrap();
    assert_eq!(ed2.score().title(), "roundtrip");
    ed2.redo().unwrap();
    assert_eq!(ed2.score().title(), "changed");
}

fn tampered(mutate: impl FnOnce(&mut Value)) -> Value {
    let ed = build();
    let mut v = score_to_json(ed.score());
    mutate(&mut v);
    v
}

#[test]
fn tampered_score_refs_duplicates_and_version_are_rejected() {
    let v = tampered(|v| {
        v["notes"][0]["measure_id"] = serde_json::json!(999);
    });
    assert!(matches!(
        score_from_json(&v),
        Err(ScoreError::MeasureNotFound(_))
    ));

    let v = tampered(|v| {
        let dup = v["parts"][0].clone();
        v["parts"].as_array_mut().unwrap().push(dup);
    });
    assert!(matches!(
        score_from_json(&v),
        Err(ScoreError::DuplicateId(_))
    ));

    let v = tampered(|v| {
        v["version"] = serde_json::json!(999);
    });
    let err = score_from_json(&v).unwrap_err();
    assert!(err.to_string().contains("unsupported version"), "{err}");

    let v = tampered(|v| {
        v["notes"][0]["kind"]["accidental"] = serde_json::json!("bogus");
    });
    assert!(score_from_json(&v).is_err());
}
