use kss_core::{MicroBpm, PPQ, SampleRate};
use kss_score_model::*;

fn sr() -> SampleRate {
    SampleRate::new(48_000).unwrap()
}
fn bpm(v: f64) -> MicroBpm {
    MicroBpm::from_bpm_f64(v).unwrap()
}

fn note_kind(step: Step, octave: i32) -> ScoreElementKind {
    ScoreElementKind::Note {
        step,
        alter_centi: 0,
        octave,
        accidental: None,
    }
}

fn build() -> ScoreEditor {
    let score = Score::new("t", sr(), bpm(120.0));
    let mut ed = ScoreEditor::new(score);
    let pid = ed.score().alloc_part_id();
    ed.execute(ScoreCommand::AddPart(
        Part::new(pid, "P1", "Piano", None, None, 1).unwrap(),
    ))
    .unwrap();
    let mid = ed.score().alloc_measure_id();
    ed.execute(ScoreCommand::AddMeasure(Measure::new(
        mid, pid, 0, "1", None, None,
    )))
    .unwrap();
    ed
}

#[test]
fn written_ticks_dots_and_triplet() {
    assert_eq!(written_ticks(NoteType::Quarter, 0, None).unwrap(), PPQ);
    assert_eq!(
        written_ticks(NoteType::Quarter, 1, None).unwrap(),
        PPQ * 3 / 2
    );
    // 3連符の8分音符: 480 * 2/3 = 320
    assert_eq!(
        written_ticks(
            NoteType::Eighth,
            0,
            Some(TimeModification {
                actual_notes: 3,
                normal_notes: 2,
            })
        )
        .unwrap(),
        320
    );
    assert_eq!(note_kind(Step::C, 4).midi_pitch(), Some(60));
    assert_eq!(
        ScoreElementKind::Note {
            step: Step::B,
            alter_centi: -100,
            octave: 3,
            accidental: Some(Accidental::Flat),
        }
        .midi_pitch(),
        Some(58)
    );
}

#[test]
fn commands_undo_redo_and_cascade() {
    let mut ed = build();
    let pid = ed.score().parts().next().unwrap().id();
    let mid = ed.score().measures().next().unwrap().id();

    let nid = ed.score().alloc_note_id();
    let init = ScoreNoteInit {
        measure_id: Some(mid),
        staff: 1,
        voice: 1,
        offset_ticks: 0,
        duration_ticks: PPQ,
        kind: Some(note_kind(Step::C, 4)),
        note_type: Some(NoteType::Quarter),
        ..Default::default()
    };
    ed.execute(ScoreCommand::AddNote(ScoreNote::new(nid, init).unwrap()))
        .unwrap();
    assert_eq!(ed.score().note(nid).unwrap().version(), 1);

    // 更新して Undo/Redo
    // 更新は Init 経由で作り直す（同一 ID）。
    let init2 = ScoreNoteInit {
        measure_id: Some(mid),
        staff: 1,
        voice: 1,
        offset_ticks: PPQ,
        duration_ticks: PPQ / 2,
        kind: Some(note_kind(Step::D, 4)),
        note_type: Some(NoteType::Eighth),
        ..Default::default()
    };
    let upd = ScoreNote::new(nid, init2).unwrap();
    ed.execute(ScoreCommand::UpdateNote(upd)).unwrap();
    assert_eq!(ed.score().note(nid).unwrap().version(), 2);
    assert_eq!(ed.score().note(nid).unwrap().midi_pitch(), Some(62));
    ed.undo().unwrap();
    assert_eq!(ed.score().note(nid).unwrap().midi_pitch(), Some(60));
    assert_eq!(ed.score().note(nid).unwrap().version(), 1);
    ed.redo().unwrap();
    assert_eq!(ed.score().note(nid).unwrap().midi_pitch(), Some(62));

    // パート削除の級聯と Undo
    ed.execute(ScoreCommand::RemovePart(pid)).unwrap();
    assert_eq!(ed.score().note_count(), 0);
    assert_eq!(ed.score().measure_count(), 0);
    ed.undo().unwrap();
    assert_eq!(ed.score().note_count(), 1);
    assert_eq!(ed.score().measure_count(), 1);
}

#[test]
fn invalid_note_rejected_without_change() {
    let ed = build();
    let mid = ed.score().measures().next().unwrap().id();
    let nid = ed.score().alloc_note_id();
    let rev = ed.score().revision();
    let bad = ScoreNote::new(
        nid,
        ScoreNoteInit {
            measure_id: Some(mid),
            staff: 1,
            voice: 1,
            offset_ticks: 0,
            duration_ticks: 0,
            kind: Some(note_kind(Step::C, 4)),
            ..Default::default()
        },
    );
    assert!(bad.is_err());
    assert_eq!(ed.score().revision(), rev);
}

#[test]
fn playback_timing_ties_dynamics_staccato_repeat() {
    let mut ed = build();
    let pid = ed.score().parts().next().unwrap().id();
    let mid1 = ed.score().measures().next().unwrap().id();
    // 2小節目（右端に後方リピート）
    let mid2 = ed.score().alloc_measure_id();
    let mut m2 = Measure::new(mid2, pid, 1, "2", None, None);
    m2.set_right_barline(Some(Barline {
        kind: BarlineKind::LightHeavy,
        location: None,
        repeat: Some(Repeat {
            direction: RepeatDirection::Backward,
            times: None,
        }),
    }));
    ed.execute(ScoreCommand::AddMeasure(m2)).unwrap();

    let mk = |ed: &ScoreEditor,
              mid: MeasureId,
              offset: i64,
              dur: i64,
              ty: NoteType,
              step: Step,
              tie_start: bool,
              tie_stop: bool,
              arts: Vec<Articulation>|
     -> ScoreNote {
        let id = ed.score().alloc_note_id();
        ScoreNote::new(
            id,
            ScoreNoteInit {
                measure_id: Some(mid),
                staff: 1,
                voice: 1,
                offset_ticks: offset,
                duration_ticks: dur,
                kind: Some(note_kind(step, 4)),
                note_type: Some(ty),
                tie_start,
                tie_stop,
                articulations: arts,
                ..Default::default()
            },
        )
        .unwrap()
    };

    // 強弱 mf（vel 88）
    let did = ed.score().alloc_direction_id();
    ed.execute(ScoreCommand::AddDirection(
        Direction::new(did, mid1, 1, 0, DirectionKind::Dynamics(Dynamic::Mf)).unwrap(),
    ))
    .unwrap();
    // 小節1: C4 二分音符（タイ開始）。小節2: C4 四分（タイ停止）, D4 四分スタッカート。
    let n1 = mk(
        &ed,
        mid1,
        0,
        2 * PPQ,
        NoteType::Half,
        Step::C,
        true,
        false,
        vec![],
    );
    ed.execute(ScoreCommand::AddNote(n1)).unwrap();
    let n3 = mk(
        &ed,
        mid2,
        0,
        PPQ,
        NoteType::Quarter,
        Step::C,
        false,
        true,
        vec![],
    );
    ed.execute(ScoreCommand::AddNote(n3)).unwrap();
    let n4 = mk(
        &ed,
        mid2,
        PPQ,
        PPQ,
        NoteType::Quarter,
        Step::D,
        false,
        false,
        vec![Articulation::Staccato],
    );
    ed.execute(ScoreCommand::AddNote(n4)).unwrap();

    // 小節長は各1920ティック。リピート展開で2周する（タイ結合で1音/周）→ 4音。
    let notes = ed.score().playback_notes();
    assert_eq!(notes.len(), 4, "{notes:?}");
    let c_notes: Vec<_> = notes.iter().filter(|n| n.pitch == 60).collect();
    assert_eq!(c_notes.len(), 2);
    // タイ結合のC: 0..2880 ticks = 0..72000 samples（120bpm@48k、1ティック25サンプル）。
    assert_eq!(c_notes[0].start_tick, 0);
    assert_eq!(c_notes[0].end_tick, 3 * PPQ);
    assert_eq!(c_notes[0].start_sample.get(), 0);
    assert_eq!(c_notes[0].end_sample.get(), 72_000);
    assert_eq!(c_notes[0].velocity, 88);
    // D4 スタッカート: 2880..3840 ticks を半分だけ鳴らす → 終端 84000。
    let d_notes: Vec<_> = notes.iter().filter(|n| n.pitch == 62).collect();
    assert_eq!(d_notes.len(), 2);
    assert_eq!(d_notes[0].start_tick, 3 * PPQ);
    assert_eq!(d_notes[0].start_sample.get(), 72_000);
    assert_eq!(d_notes[0].end_tick, 4 * PPQ);
    assert_eq!(d_notes[0].end_sample.get(), 84_000);
    // 2周目のCは展開ティック 3840 から始まる。
    assert_eq!(c_notes[1].start_tick, 4 * PPQ);
}

#[test]
fn tempo_direction_updates_tempo_map_and_undo() {
    let mut ed = build();
    let mid = ed.score().measures().next().unwrap().id();
    let nid = ed.score().alloc_note_id();
    ed.execute(ScoreCommand::AddNote(
        ScoreNote::new(
            nid,
            ScoreNoteInit {
                measure_id: Some(mid),
                staff: 1,
                voice: 1,
                offset_ticks: 0,
                duration_ticks: PPQ,
                kind: Some(note_kind(Step::C, 4)),
                note_type: Some(NoteType::Quarter),
                ..Default::default()
            },
        )
        .unwrap(),
    ))
    .unwrap();
    let did = ed.score().alloc_direction_id();
    ed.execute(ScoreCommand::AddDirection(
        Direction::new(
            did,
            mid,
            1,
            0,
            DirectionKind::Metronome {
                beat_unit: "quarter".into(),
                dots: 0,
                per_minute_micro: 60_000_000,
            },
        )
        .unwrap(),
    ))
    .unwrap();
    assert_eq!(
        ed.score()
            .tempo_map()
            .bpm_at_tick(kss_core::TickPos(0))
            .as_bpm_f64(),
        60.0
    );
    let notes = ed.score().playback_notes();
    // 60bpm@48k: 1拍=48000サンプル。
    assert_eq!(notes[0].end_sample.get(), 48_000);
    ed.undo().unwrap();
    assert_eq!(
        ed.score()
            .tempo_map()
            .bpm_at_tick(kss_core::TickPos(0))
            .as_bpm_f64(),
        120.0
    );
}
