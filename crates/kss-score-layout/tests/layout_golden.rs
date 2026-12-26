//! レイアウトの決定論的ゴールデンスナップショットと要素網羅の検証。
//!
//! 外部エングレーバはここでは使わない（製品にもテストにも必須依存にしない）。
//! MuseScore を使う oracle テストは環境変数／コマンド存在時のみ任意実行する。

use kss_core::{MicroBpm, PPQ, SampleRate};
use kss_score_layout::{CurveKind, GlyphRole, LayoutOptions, LineKind, TextRole, layout_score};
use kss_score_model::{
    Clef, Direction, DirectionKind, Dynamic, KeySignature, Lyric, Measure, NoteType, Part, Score,
    ScoreElementKind, ScoreNote, ScoreNoteInit, SlurKind, SlurMark, Step,
};
use kss_score_xml::import_str;

fn sr() -> SampleRate {
    SampleRate::new(48_000).unwrap()
}
fn bpm(v: f64) -> MicroBpm {
    MicroBpm::from_bpm_f64(v).unwrap()
}

fn normalize_newlines(s: &str) -> String {
    s.replace("\r\n", "\n")
}

#[test]
fn normalize_newlines_handles_crlf_and_lf() {
    let lf = "a\nb\n";
    let crlf = "a\r\nb\r\n";
    assert_eq!(normalize_newlines(lf), normalize_newlines(crlf));
    assert_eq!(normalize_newlines(crlf), "a\nb\n");
}

fn fixture_score() -> Score {
    let xml = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../kss-score-xml/tests/fixtures/musescore_subset.musicxml"
    ))
    .unwrap();
    let (score, report) = import_str(&xml, sr(), bpm(120.0)).unwrap();
    assert!(report.unsupported_elements.is_empty(), "{report:?}");
    score
}

#[test]
fn golden_subset_fixture_snapshot_is_deterministic() {
    let score = fixture_score();
    let options = LayoutOptions::default();
    let a = layout_score(&score, &options);
    let b = layout_score(&score, &options);
    assert_eq!(a.snapshot(), b.snapshot(), "layout must be deterministic");
    let golden_path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/subset_layout.golden"
    );
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(golden_path, a.snapshot()).unwrap();
    }
    let actual = a.snapshot();
    let expected_raw = std::fs::read_to_string(golden_path).unwrap_or_default();
    let expected = normalize_newlines(&expected_raw);
    let actual_norm = normalize_newlines(&actual);
    if actual_norm != expected {
        // 差分の先頭だけ表示する（ enorme な golden diff を避ける）。
        let actual = a.snapshot();
        for (i, (x, y)) in actual.lines().zip(expected.lines()).enumerate() {
            if x != y {
                panic!(
                    "golden mismatch at line {}:\n actual: {x}\n expect: {y}",
                    i + 1
                );
            }
        }
        panic!(
            "golden length mismatch: actual {} lines, expect {} lines",
            actual.lines().count(),
            expected.lines().count()
        );
    }
}

#[test]
fn justify_systems_fills_content_width_and_keeps_new_golden() {
    let score = fixture_score();
    let legacy = LayoutOptions::default();
    let justified = LayoutOptions {
        justify_systems: true,
        ..LayoutOptions::default()
    };
    let a = layout_score(&score, &legacy);
    let b = layout_score(&score, &justified);
    assert_eq!(b.snapshot(), layout_score(&score, &justified).snapshot());
    let content_right = justified.page_width - justified.margin_right;
    let first_part = b.measures[0].part_id;
    for sys in &b.systems {
        let mut measures: Vec<_> = b
            .measures
            .iter()
            .filter(|m| m.system == sys.index && m.part_id == first_part)
            .collect();
        measures.sort_by_key(|m| m.index);
        assert!(!measures.is_empty());
        let last = measures.last().unwrap();
        assert!(
            (last.x + last.width - content_right).abs() < 0.01,
            "system {} justified right edge {} != {}",
            sys.index,
            last.x + last.width,
            content_right
        );
        let justified_width: f64 = measures.iter().map(|m| m.width).sum();
        let legacy_width: f64 = a
            .measures
            .iter()
            .filter(|m| m.system == sys.index && m.part_id == first_part)
            .map(|m| m.width)
            .sum();
        assert!(justified_width > legacy_width, "extra width distributed");
    }
    // 既存フラグ false の snapshot は変化しない。
    assert_eq!(
        a.snapshot(),
        layout_score(&score, &LayoutOptions::default()).snapshot()
    );

    let golden_path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/justified_layout.golden"
    );
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(golden_path, b.snapshot()).unwrap();
    }
    let actual = normalize_newlines(&b.snapshot());
    let expected = normalize_newlines(&std::fs::read_to_string(golden_path).unwrap_or_default());
    if actual != expected {
        for (i, (x, y)) in actual.lines().zip(expected.lines()).enumerate() {
            if x != y {
                panic!(
                    "justified golden mismatch at line {}:\n actual: {x}\n expect: {y}",
                    i + 1
                );
            }
        }
        panic!(
            "justified golden length mismatch: actual {} lines, expect {} lines",
            actual.lines().count(),
            expected.lines().count()
        );
    }
}

#[test]
fn engraving_features_are_present_in_fixture_layout() {
    let score = fixture_score();
    let layout = layout_score(&score, &LayoutOptions::default());
    assert!(!layout.pages.is_empty());
    assert!(!layout.systems.is_empty());
    assert_eq!(layout.measures.len(), 3);

    let has = |role: GlyphRole| layout.glyphs_of(role).into_iter().next().is_some();
    assert!(has(GlyphRole::Clef), "clef glyphs");
    assert!(has(GlyphRole::KeySignature), "key signature glyphs");
    assert!(has(GlyphRole::TimeSignature), "time signature glyphs");
    assert!(has(GlyphRole::Notehead), "noteheads");
    assert!(has(GlyphRole::Rest), "rests");
    assert!(has(GlyphRole::Dot), "augmentation dot");
    assert!(has(GlyphRole::Accidental), "accidental");
    assert!(has(GlyphRole::Flag), "unbeamed 8th flag or equivalent");
    assert!(has(GlyphRole::Dynamic), "dynamics glyphs");
    assert!(!layout.lines_of(LineKind::Staff).is_empty());
    assert!(!layout.lines_of(LineKind::Barline).is_empty());
    assert!(!layout.lines_of(LineKind::Stem).is_empty());
    assert!(!layout.lines_of(LineKind::Beam).is_empty(), "fixture beams");
    assert!(
        layout.curves.iter().any(|c| c.kind == CurveKind::Tie),
        "fixture tie"
    );
    assert!(
        layout.curves.iter().any(|c| c.kind == CurveKind::Slur),
        "fixture slur"
    );
    assert!(!layout.texts_of(TextRole::Tempo).is_empty());
    assert!(!layout.texts_of(TextRole::Lyric).is_empty());
    // 2 スタッフ（ピアノ）が同じ段に配置される。
    let system = &layout.systems[0];
    assert!(system.staff_tops.len() >= 2);
    assert!(system.staff_tops[1] > system.staff_tops[0] + 4.0 * layout.options.staff_space);
}

fn ledger_score() -> Score {
    let mut score = Score::new("Ledger", sr(), bpm(120.0));
    let pid = score.alloc_part_id();
    let mid = score.alloc_measure_id();
    // 直接モデルを構築（レイアウト単体テスト用）。
    let part = Part::new(pid, "P1", "Piano", None, None, 1).unwrap();
    let measure = Measure::new(mid, pid, 0, "1", None, None);
    let attrs = kss_score_model::StaffAttributes::new(
        score.alloc_attributes_id(),
        mid,
        1,
        Some(480),
        Some(KeySignature {
            fifths: 0,
            mode: None,
        }),
        Some(kss_core::TimeSignature::DEFAULT),
        vec![Clef {
            sign: "G".into(),
            line: Some(2),
            clef_octave_change: 0,
        }],
        None,
    )
    .unwrap();
    let n1 = ScoreNote::new(
        score.alloc_note_id(),
        ScoreNoteInit {
            measure_id: Some(mid),
            staff: 1,
            voice: 1,
            offset_ticks: 0,
            duration_ticks: PPQ,
            kind: Some(ScoreElementKind::Note {
                step: Step::C,
                alter_centi: 0,
                octave: 3,
                accidental: None,
            }),
            note_type: Some(NoteType::Quarter),
            ..Default::default()
        },
    )
    .unwrap();
    let n2 = ScoreNote::new(
        score.alloc_note_id(),
        ScoreNoteInit {
            measure_id: Some(mid),
            staff: 1,
            voice: 1,
            offset_ticks: PPQ,
            duration_ticks: PPQ,
            kind: Some(ScoreElementKind::Rest),
            note_type: Some(NoteType::Quarter),
            ..Default::default()
        },
    )
    .unwrap();
    let dyn_dir = Direction::new(
        score.alloc_direction_id(),
        mid,
        1,
        PPQ * 2,
        DirectionKind::Dynamics(Dynamic::Mf),
    )
    .unwrap();
    let lyric_note = ScoreNote::new(
        score.alloc_note_id(),
        ScoreNoteInit {
            measure_id: Some(mid),
            staff: 1,
            voice: 1,
            offset_ticks: PPQ * 2,
            duration_ticks: PPQ,
            kind: Some(ScoreElementKind::Note {
                step: Step::G,
                alter_centi: 0,
                octave: 5,
                accidental: None,
            }),
            note_type: Some(NoteType::Quarter),
            lyrics: vec![Lyric {
                number: Some("1".into()),
                syllabic: Some("single".into()),
                text: "la".into(),
            }],
            slurs: vec![SlurMark {
                number: 1,
                kind: SlurKind::Start,
            }],
            ..Default::default()
        },
    )
    .unwrap();
    let slur_end = ScoreNote::new(
        score.alloc_note_id(),
        ScoreNoteInit {
            measure_id: Some(mid),
            staff: 1,
            voice: 1,
            offset_ticks: PPQ * 3,
            duration_ticks: PPQ,
            kind: Some(ScoreElementKind::Note {
                step: Step::A,
                alter_centi: 0,
                octave: 5,
                accidental: None,
            }),
            note_type: Some(NoteType::Quarter),
            slurs: vec![SlurMark {
                number: 1,
                kind: SlurKind::Stop,
            }],
            ..Default::default()
        },
    )
    .unwrap();
    // Score::from_collections で整合性を検証して構築する。
    let mut notes = vec![n1, n2, lyric_note, slur_end];
    // 実際の ScoreNote の measure_id は same mid なので from_collections で入る。
    notes.sort_by_key(|n| n.id().as_u64());
    score = Score::from_collections(
        "Ledger",
        score.tempo_map().clone(),
        480,
        vec![part],
        vec![measure],
        notes,
        vec![dyn_dir],
        vec![attrs],
    )
    .unwrap();
    score
}

#[test]
fn ledger_lines_and_slur_are_laid_out() {
    let score = ledger_score();
    let layout = layout_score(&score, &LayoutOptions::default());
    assert!(!layout.lines_of(LineKind::Ledger).is_empty());
    assert!(layout.curves.iter().any(|c| c.kind == CurveKind::Slur));
    assert!(!layout.texts_of(TextRole::Lyric).is_empty());
}

#[test]
fn pagination_and_cursor_sync() {
    let mut score = Score::new("Long", sr(), bpm(120.0));
    let pid = score.alloc_part_id();
    let part = Part::new(pid, "P1", "Piano", None, None, 1).unwrap();
    let mut measures = Vec::new();
    let mut notes = Vec::new();
    let mut attrs = Vec::new();
    let n_measures = 16u32;
    for i in 0..n_measures {
        let mid = score.alloc_measure_id();
        measures.push(Measure::new(mid, pid, i, (i + 1).to_string(), None, None));
        if i == 0 {
            attrs.push(
                kss_score_model::StaffAttributes::new(
                    score.alloc_attributes_id(),
                    mid,
                    1,
                    Some(480),
                    Some(KeySignature {
                        fifths: 0,
                        mode: None,
                    }),
                    Some(kss_core::TimeSignature::DEFAULT),
                    vec![Clef {
                        sign: "G".into(),
                        line: Some(2),
                        clef_octave_change: 0,
                    }],
                    None,
                )
                .unwrap(),
            );
        }
        for k in 0..4 {
            let nid = ScoreNote::new(
                score.alloc_note_id(),
                ScoreNoteInit {
                    measure_id: Some(mid),
                    staff: 1,
                    voice: 1,
                    offset_ticks: k * PPQ,
                    duration_ticks: PPQ,
                    kind: Some(ScoreElementKind::Note {
                        step: Step::C,
                        alter_centi: 0,
                        octave: 4,
                        accidental: None,
                    }),
                    note_type: Some(NoteType::Quarter),
                    ..Default::default()
                },
            )
            .unwrap();
            notes.push(nid);
        }
    }
    score = Score::from_collections(
        "Long",
        score.tempo_map().clone(),
        480,
        vec![part],
        measures,
        notes,
        Vec::new(),
        attrs,
    )
    .unwrap();
    let opts = LayoutOptions {
        page_width: 420.0,
        page_height: 320.0,
        ..LayoutOptions::default()
    };
    let layout = layout_score(&score, &opts);
    assert!(layout.pages.len() > 1, "long score must paginate");
    assert!(layout.systems.len() > 1, "long score must break systems");
    // 再生カーソルはテンポ 120BPM・48kHz で 1 拍 = 24000 samples。
    let c0 = layout.cursor_at_sample(0, score.tempo_map());
    let c1 = layout.cursor_at_sample(24_000, score.tempo_map());
    assert_eq!(c0.tick, 0);
    assert_eq!(c1.tick, PPQ);
    assert!(c1.x > c0.x);
    let end = layout.cursor_at_sample(1_000_000, score.tempo_map());
    assert!(end.tick >= PPQ * 4 * n_measures as i64 - 1 || end.page > 0);
}

#[test]
fn optional_musescore_oracle_is_never_required() {
    // 外部エングレーバはテスト用オラクルとしてのみ扱う。
    // 製品コード・必須テストには組み込まないため、コマンド存在確認のみ。
    let has_oracle = std::process::Command::new("mscore")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
        || std::process::Command::new("musescore")
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
    if !has_oracle {
        eprintln!("MuseScore oracle not installed; skipping optional roundtrip check");
    }
    let layout = layout_score(&fixture_score(), &LayoutOptions::default());
    assert!(!layout.glyphs.is_empty());
}

#[test]
fn tuplet_bracket_number_and_repeat_barlines_are_laid_out() {
    let score = fixture_score();
    let layout = layout_score(&score, &LayoutOptions::default());
    // 連符の括弧と数字（3連符の "3"）。
    assert!(
        !layout.lines_of(LineKind::TupletBracket).is_empty(),
        "tuplet bracket"
    );
    let numbers = layout.texts_of(TextRole::TupletNumber);
    assert_eq!(numbers.len(), 1, "{numbers:?}");
    assert_eq!(numbers[0].text, "3");
    // リピート記号のドットと小節線種別（太線／細線）が描画される。
    assert!(
        !layout.glyphs_of(GlyphRole::RepeatDot).is_empty(),
        "repeat dots"
    );
    assert!(
        layout
            .lines_of(LineKind::Barline)
            .iter()
            .any(|l| l.thickness > 0.3 * layout.options.staff_space),
        "repeat barline thick stroke"
    );
}

#[test]
fn multi_voice_lyric_and_dynamics_collisions_are_resolved() {
    let mut score = Score::new("Collision", sr(), bpm(120.0));
    let pid = score.alloc_part_id();
    let mid = score.alloc_measure_id();
    let part = Part::new(pid, "P1", "Singer", None, None, 1).unwrap();
    let measure = Measure::new(mid, pid, 0, "1", None, None);
    let attrs = kss_score_model::StaffAttributes::new(
        score.alloc_attributes_id(),
        mid,
        1,
        Some(480),
        Some(KeySignature {
            fifths: 0,
            mode: None,
        }),
        Some(kss_core::TimeSignature::DEFAULT),
        vec![Clef {
            sign: "G".into(),
            line: Some(2),
            clef_octave_change: 0,
        }],
        None,
    )
    .unwrap();
    let mut notes = Vec::new();
    // 声部 1: 高い音 + 歌詞 + 強弱。
    for (off, step) in [
        (0, Step::C),
        (PPQ, Step::D),
        (2 * PPQ, Step::E),
        (3 * PPQ, Step::F),
    ] {
        notes.push(
            ScoreNote::new(
                score.alloc_note_id(),
                ScoreNoteInit {
                    measure_id: Some(mid),
                    staff: 1,
                    voice: 1,
                    offset_ticks: off,
                    duration_ticks: PPQ,
                    kind: Some(ScoreElementKind::Note {
                        step,
                        alter_centi: 0,
                        octave: 5,
                        accidental: None,
                    }),
                    note_type: Some(NoteType::Quarter),
                    lyrics: if off == 0 {
                        vec![Lyric {
                            number: Some("1".into()),
                            syllabic: Some("single".into()),
                            text: "la".into(),
                        }]
                    } else {
                        Vec::new()
                    },
                    ..Default::default()
                },
            )
            .unwrap(),
        );
    }
    // 声部 2: 同時刻の低い音（符幹は下向き、水平オフセットが離れる）。
    notes.push(
        ScoreNote::new(
            score.alloc_note_id(),
            ScoreNoteInit {
                measure_id: Some(mid),
                staff: 1,
                voice: 2,
                offset_ticks: 0,
                duration_ticks: PPQ,
                kind: Some(ScoreElementKind::Note {
                    step: Step::C,
                    alter_centi: 0,
                    octave: 4,
                    accidental: None,
                }),
                note_type: Some(NoteType::Quarter),
                ..Default::default()
            },
        )
        .unwrap(),
    );
    notes.push(
        ScoreNote::new(
            score.alloc_note_id(),
            ScoreNoteInit {
                measure_id: Some(mid),
                staff: 1,
                voice: 2,
                offset_ticks: PPQ,
                duration_ticks: PPQ,
                kind: Some(ScoreElementKind::Note {
                    step: Step::D,
                    alter_centi: 0,
                    octave: 4,
                    accidental: None,
                }),
                note_type: Some(NoteType::Quarter),
                ..Default::default()
            },
        )
        .unwrap(),
    );
    let dyn_dir = Direction::new(
        score.alloc_direction_id(),
        mid,
        1,
        0,
        DirectionKind::Dynamics(Dynamic::F),
    )
    .unwrap();
    let dyn2 = Direction::new(
        score.alloc_direction_id(),
        mid,
        1,
        PPQ / 2,
        DirectionKind::Dynamics(Dynamic::P),
    )
    .unwrap();
    score = Score::from_collections(
        "Collision",
        score.tempo_map().clone(),
        480,
        vec![part],
        vec![measure.clone()],
        notes,
        vec![dyn_dir, dyn2],
        vec![attrs],
    )
    .unwrap();
    let layout = layout_score(&score, &LayoutOptions::default());
    let v1 = layout
        .notes
        .iter()
        .find(|n| n.voice == 1 && n.tick_start == 0)
        .unwrap();
    let v2 = layout.notes.iter().find(|n| n.voice == 2).unwrap();
    assert!(
        (v2.x - v1.x).abs() > layout.options.staff_space * 0.4,
        "voices same onset must be offset: v1={} v2={}",
        v1.x,
        v2.x
    );
    // 歌詞はスタッフ直下にあり、重なりがない。
    let lyrics = layout.texts_of(TextRole::Lyric);
    assert_eq!(lyrics.len(), 1);
    let lyric = lyrics[0];
    let sp = layout.options.staff_space;
    let staff_top = layout.systems[0].staff_tops[0];
    assert!(
        lyric.y >= staff_top + 4.0 * sp && lyric.y < staff_top + 9.0 * sp,
        "lyric y={}",
        lyric.y
    );
    // 強弱グリフは歌詞や他の強弱と重ならない。
    let dyns: Vec<_> = layout.glyphs_of(GlyphRole::Dynamic);
    assert_eq!(dyns.len(), 2);
    for w in dyns.windows(2) {
        let (a, b) = (w[0], w[1]);
        let overlap_y = (a.y - b.y).abs() < sp * 1.2;
        let overlap_x = (a.x - b.x).abs() < sp * 1.5;
        assert!(
            !(overlap_x && overlap_y),
            "dynamics collide: {:?} vs {:?}",
            a,
            b
        );
    }
}

#[test]
fn hairpin_and_full_bar_rest_are_laid_out() {
    let xml = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../kss-score-xml/tests/fixtures/musescore_part_groups.musicxml"
    ))
    .unwrap();
    let (score, report) = import_str(&xml, sr(), bpm(120.0)).unwrap();
    assert!(report.unsupported_elements.is_empty(), "{report:?}");
    let layout = layout_score(&score, &LayoutOptions::default());
    // ヘアピンは crescendo の増分として 2 本線で描く。
    assert!(
        layout.lines_of(LineKind::Hairpin).len() >= 2,
        "hairpin lines {}",
        layout.lines_of(LineKind::Hairpin).len()
    );
    // 全小節休符は小節中央に置かれた全休符グリフとして描く。
    let cello = score
        .parts()
        .find(|p| p.xml_id() == "P3")
        .expect("cello part");
    let measures = score.measures_of_part(cello.id());
    let measure = measures.first().unwrap();
    let rest_notes = score.notes_in_measure(measure.id());
    let rest = rest_notes.first().expect("full bar rest");
    assert!(rest.is_rest());
    assert_eq!(rest.note_type(), Some(NoteType::Whole));
    let anchor = layout
        .notes
        .iter()
        .find(|n| n.note_id == rest.id())
        .expect("rest layout");
    let m = layout
        .measures
        .iter()
        .find(|m| m.id == measure.id())
        .unwrap();
    let center = m.content_x + (m.width - (m.content_x - m.x)) * 0.5;
    assert!(
        (anchor.x - center).abs() < 0.01,
        "full-bar rest must be centered: {} vs {center} (width {})",
        anchor.x,
        m.width
    );
    let rest_glyphs = layout.glyphs_of(GlyphRole::Rest);
    let rest_glyph = rest_glyphs
        .iter()
        .find(|g| g.note_id == Some(rest.id()))
        .expect("rest glyph");
    assert_eq!(rest_glyph.code, '\u{E4E3}');
    // グループ括弧（1 グループ）のみが横線で描かれ、パート名とグループ名がある。
    assert_eq!(score.part_groups().len(), 1);
    assert!(!layout.texts_of(TextRole::PartGroupName).is_empty());
    let system = &layout.systems[0];
    assert_eq!(system.parts.len(), 3);
    // グループ内のパート間はグループなし/後続より詰まっている。
    let d_in_group = system.parts[1].staff_tops[0] - system.parts[0].staff_tops[0];
    let d_out_group = system.parts[2].staff_tops[0] - system.parts[1].staff_tops[0];
    let expected = layout.options.part_group_gap_spaces * layout.options.staff_space;
    assert!(
        (d_out_group - d_in_group - expected).abs() < 1e-6,
        "group gap: in={d_in_group} out={d_out_group} expected gap {expected}"
    );
    // グループ間スペーシングを広げるとグループ外の間隔だけが増える。
    let wide = layout_score(
        &score,
        &LayoutOptions {
            part_group_gap_spaces: 12.0,
            ..LayoutOptions::default()
        },
    );
    let wide_in = wide.systems[0].parts[1].staff_tops[0] - wide.systems[0].parts[0].staff_tops[0];
    let wide_out = wide.systems[0].parts[2].staff_tops[0] - wide.systems[0].parts[1].staff_tops[0];
    assert!((wide_in - d_in_group).abs() < 1e-6);
    assert!(
        (wide_out - d_out_group - 8.0 * layout.options.staff_space).abs() < 1e-6,
        "group gap wide: in={wide_in} out={wide_out}"
    );
}

fn multipart_fixture_score() -> Score {
    let xml = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../kss-score-xml/tests/fixtures/musescore_multipart.musicxml"
    ))
    .unwrap();
    let (score, report) = import_str(&xml, sr(), bpm(120.0)).unwrap();
    assert!(report.unsupported_elements.is_empty(), "{report:?}");
    score
}

#[test]
fn golden_multipart_fixture_snapshot_is_deterministic() {
    let score = multipart_fixture_score();
    let options = LayoutOptions::default();
    let a = layout_score(&score, &options);
    let b = layout_score(&score, &options);
    assert_eq!(a.snapshot(), b.snapshot(), "layout must be deterministic");
    let golden_path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/multipart_layout.golden"
    );
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(golden_path, a.snapshot()).unwrap();
    }
    let actual = normalize_newlines(&a.snapshot());
    let expected = normalize_newlines(&std::fs::read_to_string(golden_path).unwrap_or_default());
    if actual != expected {
        for (i, (x, y)) in actual.lines().zip(expected.lines()).enumerate() {
            if x != y {
                panic!(
                    "multipart golden mismatch at line {}:\n actual: {x}\n expect: {y}",
                    i + 1
                );
            }
        }
        panic!(
            "multipart golden length mismatch: actual {} lines, expect {} lines",
            actual.lines().count(),
            expected.lines().count()
        );
    }
}

#[test]
fn multipart_layout_groups_staves_brackets_spacing_and_labels() {
    let score = multipart_fixture_score();
    let layout = layout_score(&score, &LayoutOptions::default());
    assert_eq!(score.part_count(), 3);
    assert_eq!(score.measure_count(), 6);
    assert_eq!(layout.measures.len(), 6, "3 parts x 2 measures");
    assert!(
        !layout.lines_of(LineKind::Bracket).is_empty(),
        "system bracket"
    );
    assert!(
        !layout.lines_of(LineKind::Brace).is_empty(),
        "multi-staff brace"
    );
    let system = &layout.systems[0];
    assert_eq!(system.parts.len(), 3);
    assert_eq!(system.parts[0].name, "Piano");
    assert_eq!(system.parts[0].abbreviation.as_deref(), Some("Pno."));
    assert_eq!(system.parts[0].staff_count, 2);
    assert_eq!(system.parts[1].name, "Violin");
    assert_eq!(system.parts[1].staff_count, 1);
    assert_eq!(system.parts[2].name, "Violoncello");
    assert!(system.parts[0].bracket && system.parts[1].bracket && system.parts[2].bracket);
    assert!(system.parts[0].brace);
    assert!(!system.parts[1].brace);
    // 全スタッフ（2 + 1 + 1）がパート順に縦に並び、パート間は追加余白ぶん離れる。
    assert_eq!(system.staff_tops.len(), 4);
    let sp = layout.options.staff_space;
    assert!(system.parts[0].staff_tops[1] > system.parts[0].staff_tops[0]);
    assert!(system.parts[1].staff_tops[0] > system.parts[0].staff_tops[0]);
    assert!(system.parts[2].staff_tops[0] > system.parts[1].staff_tops[0]);
    // 同じ小節 index の各パート小節は同じ x/幅で整列する。
    let first_idx: Vec<_> = layout.measures.iter().filter(|m| m.index == 0).collect();
    assert_eq!(first_idx.len(), 3);
    assert!(
        first_idx
            .windows(2)
            .all(|w| w[0].x == w[1].x && w[0].width == w[1].width)
    );
    let first_part_id = system.parts[0].part_id;
    let second_part_id = system.parts[1].part_id;
    assert!(first_idx.iter().any(|m| m.part_id == first_part_id));
    assert!(first_idx.iter().any(|m| m.part_id == second_part_id));
    // パート名が表示され、曲が 2 段になると省略名が使われる。
    assert_eq!(layout.texts_of(TextRole::PartName).len(), 3);
    let narrow = layout_score(
        &score,
        &LayoutOptions {
            max_measures_per_system: Some(1),
            ..LayoutOptions::default()
        },
    );
    assert!(narrow.systems.len() >= 2);
    assert!(!narrow.texts_of(TextRole::PartAbbreviation).is_empty());
    assert!(
        narrow
            .texts_of(TextRole::PartAbbreviation)
            .iter()
            .any(|t| t.text == "Vc.")
    );
    // パート間スペーシングを広げるとパート間距離だけが増える。
    let wide = layout_score(
        &score,
        &LayoutOptions {
            part_gap_spaces: 10.0,
            ..LayoutOptions::default()
        },
    );
    let base_delta =
        layout.systems[0].parts[1].staff_tops[0] - layout.systems[0].parts[0].staff_tops[0];
    let wide_delta =
        wide.systems[0].parts[1].staff_tops[0] - wide.systems[0].parts[0].staff_tops[0];
    assert!((wide_delta - base_delta - 6.0 * sp).abs() < 1e-6);
    // 全パート分の音符配置が存在し、再生カーソルも動く。
    assert_eq!(layout.notes.len(), 19);
    let c0 = layout.cursor_at_tick(0);
    let c1 = layout.cursor_at_tick(PPQ);
    assert!(c1.x > c0.x);
}
