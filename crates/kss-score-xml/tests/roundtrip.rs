use kss_core::{MicroBpm, PPQ, SampleRate};
use kss_score_model::{Score, ScoreElementKind};
use kss_score_xml::{ImportReport, import_str, to_musicxml};

fn sr() -> SampleRate {
    SampleRate::new(48_000).unwrap()
}
fn bpm(v: f64) -> MicroBpm {
    MicroBpm::from_bpm_f64(v).unwrap()
}

fn fixture() -> String {
    std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/musescore_subset.musicxml"
    ))
    .unwrap()
}

fn import_fixture() -> (Score, ImportReport) {
    import_str(&fixture(), sr(), bpm(120.0)).unwrap()
}

/// 内部 ID を除いた意味比較用サマリ（往復の「意味が保たれる」判定）。
fn summarize(score: &Score) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    out.push(format!("title={}", score.title()));
    out.push(format!("divisions={}", score.divisions()));
    for e in score.tempo_map().events() {
        out.push(format!("tempo@{}={}", e.tick.get(), e.bpm.micro()));
    }
    let part_xml = |pid: kss_score_model::PartId| -> String {
        score
            .part(pid)
            .map(|p| p.xml_id().to_string())
            .unwrap_or_default()
    };
    for p in score.parts() {
        out.push(format!(
            "part {:?} name={:?} abbr={:?} inst={:?} staves={}",
            p.xml_id(),
            p.name(),
            p.abbreviation(),
            p.instrument_name(),
            p.staff_count()
        ));
    }
    for g in score.part_groups() {
        out.push(format!(
            "part-group {} {}..{} symbol={:?} barline={:?} name={:?} abbr={:?}",
            g.number,
            g.start_part,
            g.end_part,
            g.group_symbol,
            g.group_barline,
            g.group_name,
            g.group_abbreviation
        ));
    }
    let mut measures: Vec<&kss_score_model::Measure> = score.measures().collect();
    measures.sort_by_key(|m| (part_xml(m.part_id()), m.index()));
    for m in measures {
        out.push(format!(
            "measure {}#{} num={} width={:?} left={:?} right={:?}",
            part_xml(m.part_id()),
            m.index(),
            m.number(),
            m.width(),
            m.left_barline()
                .map(|b| (b.kind.as_str(), b.location.clone(), b.repeat)),
            m.right_barline()
                .map(|b| (b.kind.as_str(), b.location.clone(), b.repeat))
        ));
        for a in score.attributes_in_measure(m.id()) {
            out.push(format!(
                "  attr {}#{} staff={} div={:?} key={:?} time={:?} clefs={:?} staves={:?}",
                part_xml(m.part_id()),
                m.index(),
                a.staff(),
                a.divisions(),
                a.key(),
                a.time().map(|t| (t.beats_per_bar(), t.beat_unit())),
                a.clefs(),
                a.staves()
            ));
        }
        for d in score.directions_in_measure(m.id()) {
            out.push(format!(
                "  dir {}#{} staff={} off={} kind={:?}",
                part_xml(m.part_id()),
                m.index(),
                d.staff(),
                d.offset_ticks(),
                d.kind()
            ));
        }
        for n in score.notes_in_measure(m.id()) {
            let kind = match n.kind() {
                ScoreElementKind::Rest => "rest".to_string(),
                ScoreElementKind::Note {
                    step,
                    alter_centi,
                    octave,
                    accidental,
                } => format!(
                    "note {}{} oct{} acc={:?} midi={:?}",
                    step.as_str(),
                    alter_centi,
                    octave,
                    accidental,
                    n.midi_pitch()
                ),
            };
            out.push(format!(
                "  {} {}#{} staff={} voice={} off={} dur={} chord={} type={:?} dots={} tm={:?} tie={}/{} beams={:?} slurs={:?} arts={:?} lyrics={:?} stem={:?} tuplet={:?}",
                part_xml(m.part_id()),
                m.index(),
                "",
                n.staff(),
                n.voice(),
                n.offset_ticks(),
                n.duration_ticks(),
                n.is_chord_tone(),
                n.note_type().map(|t| t.as_str()),
                n.dots(),
                n.time_modification(),
                n.tie_start(),
                n.tie_stop(),
                n.beams(),
                n.slurs(),
                n.articulations(),
                n.lyrics(),
                n.stem().map(|s| s.as_str()),
                n.tuplet_marks()
            ));
            let _ = kind;
            // kind の文字列も含める（上の行に埋め込む代わりに別行で保持する）。
            out.push(format!("    kind={kind}"));
        }
    }
    out
}

#[test]
fn fixture_imports_with_expected_content() {
    let (score, report) = import_fixture();
    assert_eq!(score.title(), "Subset Fixture");
    assert_eq!(score.part_count(), 1);
    assert_eq!(
        score
            .part(score.parts().next().unwrap().id())
            .unwrap()
            .staff_count(),
        2
    );
    assert_eq!(score.measure_count(), 3);
    assert_eq!(score.divisions(), 480);
    // 調号・拍子・クレフ
    let mid1 = score
        .measures()
        .filter(|m| m.index() == 0)
        .map(|m| m.id())
        .next()
        .unwrap();
    let attrs = score.attributes_in_measure(mid1);
    assert!(
        attrs
            .iter()
            .any(|a| a.key().is_some_and(|k| k.fifths == -2))
    );
    assert!(attrs.iter().any(|a| {
        a.time()
            .is_some_and(|t| t.beats_per_bar() == 4 && t.beat_unit() == 4)
    }));
    assert!(
        attrs
            .iter()
            .any(|a| { a.clefs().iter().any(|c| c.sign == "F" && c.line == Some(4)) })
    );
    // テンポ 120 がテンポマップに反映される。
    assert_eq!(
        score
            .tempo_map()
            .bpm_at_tick(kss_core::TickPos(0))
            .as_bpm_f64(),
        120.0
    );
    assert!(report.unsupported_elements.is_empty(), "{report:?}");
}

#[test]
fn roundtrip_preserves_fixture_semantics() {
    let (score, report1) = import_fixture();
    let exported = to_musicxml(&score);
    // MuseScore 互換の最低限の形（宣言・DOCTYPE・part-list・part）。
    assert!(exported.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
    assert!(exported.contains("<score-partwise version=\"3.1\">"));
    assert!(exported.contains("<score-part id=\"P1\">"));
    assert!(exported.contains("<part-name>Piano</part-name>"));
    let (score2, report2) = import_str(&exported, sr(), bpm(120.0)).unwrap();
    assert!(report1.unsupported_elements.is_empty());
    assert!(report2.unsupported_elements.is_empty(), "{report2:?}");
    let a = summarize(&score);
    let b = summarize(&score2);
    if a != b {
        for (x, y) in a.iter().zip(b.iter()) {
            if x != y {
                eprintln!("DIFF\n  first:  {x}\n  second: {y}");
            }
        }
        if a.len() != b.len() {
            eprintln!("len {} vs {}", a.len(), b.len());
        }
    }
    assert_eq!(a, b);
    // 2周目の往復でも安定する。
    let exported2 = to_musicxml(&score2);
    let (score3, _) = import_str(&exported2, sr(), bpm(120.0)).unwrap();
    assert_eq!(summarize(&score2), summarize(&score3));
}

#[test]
fn playback_timing_triplet_tie_chord_repeat_and_dynamics() {
    let (score, _) = import_fixture();
    let notes = score.playback_notes();
    // 120bpm@48k: 1ティック = 25サンプル。3連符2音目 G4 は 320ティックから。
    let g = notes
        .iter()
        .find(|n| n.pitch == 67 && n.start_tick == 320)
        .unwrap();
    assert_eq!(g.start_sample.get(), 8_000);
    // 付点四分 D5 は3連符の次（480ティック=12000サンプル）、アクセントで vel 88+16。
    let d = notes
        .iter()
        .find(|n| n.pitch == 74 && n.start_tick == 960)
        .unwrap();
    assert_eq!(d.start_sample.get(), 24_000);
    assert_eq!(d.velocity, 104);
    assert_eq!(d.end_tick - d.start_tick, PPQ * 3 / 2);
    // タイされた F5（77）は小節1末尾から小節2頭へ結合し、1周につき1回だけ鳴る。
    let f5: Vec<_> = notes.iter().filter(|n| n.pitch == 77).collect();
    assert_eq!(f5.len(), 2, "{f5:?}"); // リピート2周分（小節3には F5 は無い）
    assert_eq!(f5[0].start_tick, 2880);
    assert_eq!(f5[0].end_tick, 4800);
    // 和音 A4（69）は F5 と同じ開始。
    assert!(notes.iter().any(|n| n.pitch == 69 && n.start_tick == 3840));
    // ダブルシャープ F4 は G4 と同じ音高だが表記は別。3小節目（リピート後）の位置:
    // 展開順は 1,2,1,2,3 なので小節3は 4小節分後（15360ティック）から始まる。
    let fx = notes
        .iter()
        .find(|n| n.pitch == 67 && n.start_tick == 15360 + PPQ)
        .unwrap();
    assert_eq!(fx.start_sample.get(), (15360 + PPQ) * 25);
    // 小節2の p 指示が効く: 小節2頭の F5 の継続後に鳴る E5（76）は vel 56（p）。
    let e5_m2 = notes
        .iter()
        .find(|n| n.pitch == 76 && n.start_tick == 3840 + PPQ)
        .unwrap();
    assert_eq!(e5_m2.velocity, 56);
    // イベント列はサンプル順（同サンプルでは NoteOff 先行）。
    let events = score.playback_events();
    assert!(events.windows(2).all(|w| w[0].sample <= w[1].sample));
    assert_eq!(events.len(), notes.len() * 2);
    let _ = PPQ;
}

#[test]
fn multipart_fixture_roundtrip_preserves_all_parts() {
    let xml = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/musescore_multipart.musicxml"
    ))
    .unwrap();
    let (score, report) = import_str(&xml, sr(), bpm(120.0)).unwrap();
    assert!(report.unsupported_elements.is_empty(), "{report:?}");
    assert_eq!(score.part_count(), 3);
    assert_eq!(score.measure_count(), 6);
    let parts: Vec<_> = score.parts().collect();
    assert_eq!(parts[0].name(), "Piano");
    assert_eq!(parts[0].abbreviation(), Some("Pno."));
    assert_eq!(parts[0].staff_count(), 2);
    assert_eq!(parts[1].name(), "Violin");
    assert_eq!(parts[1].abbreviation(), Some("Vln."));
    assert_eq!(parts[1].staff_count(), 1);
    assert_eq!(parts[2].name(), "Violoncello");
    assert_eq!(parts[2].abbreviation(), Some("Vc."));
    assert_eq!(parts[2].staff_count(), 1);
    // 3 パートすべてが再生イベントへ出る（同一小節の同時発音も含む）。
    let events = score.playback_events();
    let event_parts: std::collections::BTreeSet<u64> =
        events.iter().map(|e| e.part_id.as_u64()).collect();
    assert_eq!(event_parts.len(), 3, "{events:?}");
    let notes = score.playback_notes();
    assert!(
        notes
            .iter()
            .any(|n| n.part_id == parts[0].id() && n.pitch == 72)
    );
    assert!(
        notes
            .iter()
            .any(|n| n.part_id == parts[1].id() && n.pitch == 67)
    );
    assert!(
        notes
            .iter()
            .any(|n| n.part_id == parts[2].id() && n.pitch == 48)
    );

    let exported = to_musicxml(&score);
    assert_eq!(exported.matches("<score-part id=").count(), 3);
    assert_eq!(exported.matches("<part id=").count(), 3);
    assert!(exported.contains("<part-name>Violin</part-name>"));
    assert!(exported.contains("<part-abbreviation>Vc.</part-abbreviation>"));
    let (score2, report2) = import_str(&exported, sr(), bpm(120.0)).unwrap();
    assert!(report2.unsupported_elements.is_empty(), "{report2:?}");
    assert_eq!(summarize(&score), summarize(&score2));
    let exported2 = to_musicxml(&score2);
    let (score3, report3) = import_str(&exported2, sr(), bpm(120.0)).unwrap();
    assert!(report3.unsupported_elements.is_empty(), "{report3:?}");
    assert_eq!(summarize(&score2), summarize(&score3));
}

#[test]
fn part_group_fixture_roundtrip_and_full_bar_rest() {
    let xml = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/musescore_part_groups.musicxml"
    ))
    .unwrap();
    let (score, report) = import_str(&xml, sr(), bpm(120.0)).unwrap();
    assert!(report.unsupported_elements.is_empty(), "{report:?}");
    assert_eq!(score.part_count(), 3);
    assert_eq!(score.part_groups().len(), 1);
    let g = &score.part_groups()[0];
    assert_eq!(g.number, 1);
    assert_eq!(g.start_part, "P1");
    assert_eq!(g.end_part, "P2");
    assert_eq!(g.group_symbol.as_deref(), Some("bracket"));
    assert_eq!(g.group_barline.as_deref(), Some("yes"));
    assert_eq!(g.group_name.as_deref(), Some("Strings"));
    assert_eq!(g.group_abbreviation.as_deref(), Some("Str."));

    let cello = score
        .parts()
        .find(|p| p.xml_id() == "P3")
        .expect("cello part");
    let measures = score.measures_of_part(cello.id());
    let measure = measures.first().expect("cello measure");
    let notes = score.notes_in_measure(measure.id());
    assert_eq!(notes.len(), 1);
    assert!(notes[0].is_rest());
    assert_eq!(notes[0].note_type(), Some(kss_score_model::NoteType::Whole));
    assert_eq!(notes[0].duration_ticks(), PPQ * 4);

    // ヘアピン（wedge）の取込。
    let mut wedges: Vec<_> = score
        .directions()
        .filter(|d| matches!(d.kind(), kss_score_model::DirectionKind::Wedge { .. }))
        .map(|d| (d.offset_ticks(), format!("{:?}", d.kind())))
        .collect();
    wedges.sort_unstable();
    assert_eq!(wedges.len(), 2, "{wedges:?}");
    assert!(wedges[0].1.contains("crescendo"), "{wedges:?}");
    assert!(wedges[1].1.contains("stop"), "{wedges:?}");

    let exported = to_musicxml(&score);
    assert!(exported.contains("<part-group type=\"start\" number=\"1\">"));
    assert!(exported.contains("<group-symbol>bracket</group-symbol>"));
    assert!(exported.contains("<group-name>Strings</group-name>"));
    assert!(exported.contains("<part-group type=\"stop\" number=\"1\"/>"));
    assert!(exported.contains("<rest measure=\"yes\"/>"), "{exported}");
    let (score2, report2) = import_str(&exported, sr(), bpm(120.0)).unwrap();
    assert!(report2.unsupported_elements.is_empty(), "{report2:?}");
    assert_eq!(score.part_groups(), score2.part_groups());
    let rest2 = score2
        .notes()
        .find(|n| n.is_rest() && n.staff() == 1)
        .expect("rest part");
    assert_eq!(rest2.note_type(), Some(kss_score_model::NoteType::Whole));
    // 意味往復（パートを含む全体）。
    assert_eq!(summarize(&score), summarize(&score2));
}

#[test]
fn unsupported_elements_are_reported() {
    let xml = r#"<?xml version="1.0"?>
<score-partwise version="3.1">
  <part-list><score-part id="P1"><part-name>X</part-name></score-part></part-list>
  <part id="P1">
    <measure number="1">
      <harmony><root><root-step>C</root-step></root></harmony>
      <note>
        <grace/>
        <pitch><step>C</step><octave>4</octave></pitch>
        <voice>1</voice>
        <type>eighth</type>
      </note>
      <note>
        <pitch><step>C</step><octave>4</octave></pitch>
        <duration>480</duration>
        <voice>1</voice>
        <type>quarter</type>
      </note>
      <barline location="right">
        <bar-style>light-heavy</bar-style>
        <ending type="start" number="1"/>
      </barline>
    </measure>
  </part>
</score-partwise>"#;
    let (score, report) = import_str(xml, sr(), bpm(120.0)).unwrap();
    assert_eq!(score.note_count(), 1, "grace はスキップされる");
    assert!(report.unsupported_elements.iter().any(|e| e == "harmony"));
    assert!(report.unsupported_elements.iter().any(|e| e == "grace"));
    assert!(
        report
            .unsupported_elements
            .iter()
            .any(|e| e == "barline/ending")
    );
}

#[test]
fn malformed_xml_is_an_error() {
    assert!(import_str("<score-partwise><part>", sr(), bpm(120.0)).is_err());
    assert!(import_str("<opus></opus>", sr(), bpm(120.0)).is_err());
}

#[test]
fn engine_synth_renders_score_events() {
    // スコア→再生イベント→共通エンジンの MidiSynth で実際に音が出ることの接続確認。
    let (score, _) = import_fixture();
    let mut events: Vec<kss_engine::MidiEvent> = kss_score_xml::engine_midi_events(&score);
    events.sort_by_key(|e| e.sample.get());
    let mut synth = kss_engine::MidiSynth::new(48_000).unwrap();
    let mut idx = 0usize;
    let mut max_amp = 0.0f32;
    let total = 20_000usize; // 最初の3連符＋付点音符の区間
    for frame in 0..total {
        while idx < events.len() && events[idx].sample.get() as usize <= frame {
            synth.apply(events[idx].kind);
            idx += 1;
        }
        let s = synth.next_sample().abs();
        if s > max_amp {
            max_amp = s;
        }
    }
    assert!(max_amp > 0.01, "max_amp={max_amp}");
}
