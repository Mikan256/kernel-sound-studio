//! 譜面コンテナの E2E: 新規作成 → 音符入力／編集／歌詞 IME → Undo/Redo →
//! 再生イベント・再生カーソル → MusicXML 書出 → 再取込。

use kss_container_api::{Container, SCORE_EDITOR_MANIFEST};
use kss_container_score::{ScoreEditorContainer, ScoreEditorState};
use kss_core::{MicroBpm, PPQ, SamplePos, SampleRate};
use kss_score_layout::{GlyphRole, LineKind};
use kss_score_model::{Accidental, NoteType, ScoreElementKind, Step};

fn sr() -> SampleRate {
    SampleRate::new(48_000).unwrap()
}
fn bpm(v: f64) -> MicroBpm {
    MicroBpm::from_bpm_f64(v).unwrap()
}

#[test]
fn create_edit_play_undo_and_musicxml_roundtrip() {
    let mut state = ScoreEditorState::new_score();
    // 一から作成された譜面: 1 パート・2 スタッフ・4 小節・4/4。
    assert_eq!(state.score().part_count(), 1);
    assert_eq!(state.score().parts().next().unwrap().staff_count(), 2);
    assert_eq!(state.score().measure_count(), 4);
    assert_eq!(state.layout().measures.len(), 4);
    assert!(!state.layout().glyphs_of(GlyphRole::Clef).is_empty());
    assert!(
        !state
            .layout()
            .glyphs_of(GlyphRole::TimeSignature)
            .is_empty()
    );

    // 音符入力（4 分音符 ×4）: カーソルが自動で進む。
    state.set_input_duration(NoteType::Quarter, 0);
    let n1 = state.insert_pitch(Step::C, 4, None).unwrap();
    let n2 = state.insert_pitch(Step::D, 4, None).unwrap();
    let n3 = state
        .insert_pitch(Step::E, 4, Some(Accidental::Flat))
        .unwrap();
    let n4 = state.insert_pitch(Step::F, 4, None).unwrap();
    assert_eq!(state.score().note_count(), 4);
    assert_eq!(state.cursor_tick(), PPQ * 4);
    assert_eq!(state.selected_note(), Some(n4));
    assert_eq!(state.score().note(n1).unwrap().midi_pitch(), Some(60));
    assert_eq!(state.score().note(n2).unwrap().midi_pitch(), Some(62));
    assert_eq!(state.score().note(n3).unwrap().midi_pitch(), Some(63));
    assert_eq!(state.score().note(n4).unwrap().midi_pitch(), Some(65));

    // 選択→編集（音高・音価）。Undo/Redo で戻る。
    state.select_note(n3).unwrap();
    state.set_selected_pitch(Step::E, 4, None).unwrap();
    assert_eq!(state.score().note(n3).unwrap().midi_pitch(), Some(64));
    state.set_selected_duration(NoteType::Eighth, 0).unwrap();
    assert_eq!(state.score().note(n3).unwrap().duration_ticks(), PPQ / 2);
    assert!(state.can_undo());
    state.undo().unwrap(); // duration undo
    assert_eq!(state.score().note(n3).unwrap().duration_ticks(), PPQ);
    state.undo().unwrap(); // pitch undo
    assert_eq!(state.score().note(n3).unwrap().midi_pitch(), Some(63));
    state.redo().unwrap();
    assert_eq!(state.score().note(n3).unwrap().midi_pitch(), Some(64));
    // もう一度音符へ戻して後続テストを単純化。
    state.select_note(n3).unwrap();
    state.set_selected_duration(NoteType::Quarter, 0).unwrap();

    // 歌詞 IME: composition 更新 → confirm → commit（コマンドで Undo 可能）。
    state.select_note(n1).unwrap();
    state.begin_lyric_input(None).unwrap();
    state.set_lyric_composition("かな").unwrap();
    assert_eq!(state.lyric_input().unwrap().composition, "かな");
    state.confirm_lyric_composition().unwrap();
    state.set_lyric_composition("歌").unwrap();
    state.commit_lyric_input().unwrap();
    assert!(state.lyric_input().is_none());
    let lyric_text = state
        .score()
        .note(n1)
        .unwrap()
        .lyrics()
        .first()
        .unwrap()
        .text
        .clone();
    assert_eq!(lyric_text, "かな歌");
    // 歌詞コミットを Undo して空へ戻し、Redo で復元。
    state.undo().unwrap();
    assert!(state.score().note(n1).unwrap().lyrics().is_empty());
    state.redo().unwrap();
    assert_eq!(
        state
            .score()
            .note(n1)
            .unwrap()
            .lyrics()
            .first()
            .unwrap()
            .text,
        "かな歌"
    );

    // 選択削除と Undo。
    state.select_note(n4).unwrap();
    state.delete_selected().unwrap();
    assert_eq!(state.score().note_count(), 3);
    state.undo().unwrap();
    assert_eq!(state.score().note_count(), 4);

    // 再生イベントと再生カーソル同期（120BPM/48kHz: 1 拍 = 24000 samples）。
    let events = state.playback_events();
    assert!(!events.is_empty());
    state.set_playback_sample(SamplePos(0));
    let c0 = state.playback_cursor();
    state.set_playback_sample(SamplePos(24_000));
    let c1 = state.playback_cursor();
    assert_eq!(c0.tick, 0);
    assert_eq!(c1.tick, PPQ);
    assert!(
        c1.x > c0.x,
        "cursor must advance horizontally with playback"
    );
    assert_eq!(state.tick_at_sample(SamplePos(24_000)), PPQ);

    // MusicXML 書き出し → ファイルへ保存 → 取り込み直し。
    let xml = state.export_musicxml();
    assert!(xml.contains("<score-partwise"));
    assert!(xml.contains("<staves>2</staves>"));
    let out_path =
        std::env::temp_dir().join(format!("kss-score-e2e-{}.musicxml", std::process::id()));
    state.export_musicxml_file(&out_path).unwrap();
    assert!(out_path.exists());

    let mut imported = ScoreEditorState::new_score();
    let report = imported.import_musicxml_file(&out_path).unwrap();
    let _ = std::fs::remove_file(&out_path);
    assert!(report.unsupported_elements.is_empty(), "{report:?}");
    assert_eq!(imported.score().note_count(), 4);
    // C4(60), D4(62), E4(64, 臨時記号は取り込み直後は明示なしでも音高は同じ), F4(65)
    let pitches: Vec<u8> = imported
        .score()
        .notes()
        .filter_map(|n| n.midi_pitch())
        .collect();
    assert_eq!(pitches, vec![60, 62, 64, 65]);
    let reimported_lyric = imported
        .score()
        .notes()
        .find(|n| n.id().as_u64() == 1)
        .unwrap()
        .lyrics()
        .first()
        .map(|l| l.text.clone());
    assert_eq!(reimported_lyric.as_deref(), Some("かな歌"));
    assert!(!imported.layout().glyphs_of(GlyphRole::Notehead).is_empty());
    assert!(!imported.layout().lines_of(LineKind::Staff).is_empty());
    // 再取込後の再書出も安定（意味が保たれる）。
    let xml2 = imported.export_musicxml();
    let mut again = ScoreEditorState::new_score();
    let report2 = again.import_musicxml(&xml2).unwrap();
    assert!(report2.unsupported_elements.is_empty(), "{report2:?}");
    assert_eq!(again.score().note_count(), 4);
}

#[test]
fn fixture_import_layout_has_expected_engraving() {
    let xml = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../kss-score-xml/tests/fixtures/musescore_subset.musicxml"
    ))
    .unwrap();
    let mut state = ScoreEditorState::new_score();
    let report = state.import_musicxml(&xml).unwrap();
    assert!(report.unsupported_elements.is_empty(), "{report:?}");
    assert_eq!(state.score().measure_count(), 3);
    let layout = state.layout();
    assert!(!layout.glyphs_of(GlyphRole::Dynamic).is_empty());
    assert!(!layout.lines_of(LineKind::Beam).is_empty());
    assert!(!layout.lines_of(LineKind::Stem).is_empty());
    assert!(!layout.curves.is_empty());
    assert!(
        !layout
            .texts_of(kss_score_layout::TextRole::Tempo)
            .is_empty()
    );
    // 再生イベントはタイ・リピート展開済みのモデル変換から得られる。
    assert!(!state.playback_events().is_empty());
    // 編集可能: 先頭音符を選んで変更し Undo。
    let first = state.score().notes().next().unwrap().id();
    state.select_note(first).unwrap();
    let old_pitch = state.score().note(first).unwrap().midi_pitch();
    state.set_selected_pitch(Step::C, 4, None).unwrap();
    assert_eq!(state.score().note(first).unwrap().midi_pitch(), Some(60));
    state.undo().unwrap();
    assert_eq!(state.score().note(first).unwrap().midi_pitch(), old_pitch);
}

#[test]
fn container_initialization_loads_score_assets_only_when_initialized() {
    let mut c = ScoreEditorContainer::new();
    assert!(!c.is_initialized());
    assert!(!c.assets_loaded());
    assert_eq!(c.manifest().id, SCORE_EDITOR_MANIFEST.id);
    let ctx = kss_container_api::HostContext {
        profile: kss_container_api::ProfileId::Score,
        settings: kss_container_api::Settings::new(),
        selection: kss_container_api::Selection::empty(),
        transport: kss_container_api::TransportSnapshot::stopped(),
        theme: kss_container_api::ThemeRef::DARK,
    };
    c.init(&ctx).unwrap();
    assert!(c.is_initialized());
    assert!(c.assets_loaded());
    assert_eq!(c.init_count(), 1);
    // 状態は編集可能な既定譜面を持つ。
    assert_eq!(c.state().score().measure_count(), 4);
    let _ = (sr(), bpm(120.0));
    assert!(c.state().score().notes().next().is_none());
    // モデルの基本的な音符種別が露出していることの確認。
    let _ = ScoreElementKind::Rest;
}
