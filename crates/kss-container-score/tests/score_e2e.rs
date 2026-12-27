//! 譜面コンテナの E2E: 新規作成 → 音符入力／編集／歌詞 IME → Undo/Redo →
//! 再生イベント・再生カーソル → MusicXML 書出 → 再取込。

use kss_container_api::{Container, SCORE_EDITOR_MANIFEST};
use kss_container_score::{
    CanvasTransform, KeyModifiers, ScoreEditorContainer, ScoreEditorState, ScoreView, hit_test_note,
};
use kss_core::{MicroBpm, PPQ, SamplePos, SampleRate};
use kss_score_layout::{GlyphRole, LayoutOptions, LineKind};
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

#[test]
fn canvas_hit_test_drag_nudge_and_undo() {
    let mut state = ScoreEditorState::new_score_with("Hit", 4);
    state.set_input_duration(NoteType::Quarter, 0);
    let n1 = state.insert_pitch(Step::C, 4, None).unwrap();
    let n2 = state.insert_pitch(Step::D, 4, None).unwrap();

    // レイアウト上の符頭中心がヒットテストで当たる。
    let anchor = state
        .layout()
        .notes
        .iter()
        .find(|n| n.note_id == n1)
        .unwrap()
        .clone();
    assert_eq!(
        hit_test_note(state.layout(), anchor.page, anchor.x, anchor.y),
        Some(n1)
    );
    assert_eq!(state.note_at_page_point(anchor.x, anchor.y), Some(n1));
    assert_eq!(state.note_at_page_point(0.0, 0.0), None);
    assert_eq!(
        state.select_at_page_point(anchor.x, anchor.y).unwrap(),
        Some(n1)
    );
    assert_eq!(state.selected_note(), Some(n1));

    // Canvas 座標⇔ページ座標の往復（スクロール・ズーム込み）。
    let view = ScoreView {
        page: 0,
        scroll_x: 80.0,
        scroll_y: 30.0,
        zoom: 1.5,
    };
    let t = view.transform(5.0, 7.0, 800.0, 600.0, state.layout());
    let (cx, cy) = t.to_canvas(anchor.x, anchor.y);
    let (bx, by) = t.from_canvas(cx, cy);
    assert!((bx - anchor.x).abs() < 1e-9 && (by - anchor.y).abs() < 1e-9);
    assert_eq!(t.page, 0);
    let _ = CanvasTransform::fit_scale(900.0, 1200.0, 900.0, 1200.0);

    // ドラッグで小節末尾へ横移動（4/4・4分音符なのでオフセット最大は 3拍）。
    let measure_layout = state
        .layout()
        .measures
        .iter()
        .find(|m| m.id == state.score().note(n1).unwrap().measure_id())
        .unwrap()
        .clone();
    // n1 の小節は内容量基準で 1 拍ぶん（tick_end=960）なので、末尾へドラッグすると
    // その小節内のオフセットが 960 になる。
    assert_eq!(measure_layout.tick_end - measure_layout.tick_start, PPQ);
    let changed = state
        .drag_selected_to_page_x(measure_layout.x + measure_layout.width - 1.0)
        .unwrap();
    assert!(changed);
    assert_eq!(state.score().note(n1).unwrap().offset_ticks(), PPQ);
    state.undo().unwrap();
    assert_eq!(state.score().note(n1).unwrap().offset_ticks(), 0);

    // 横移動（nudge）と Undo。n2 は内容量基準で次の小節の先頭に入っている。
    state.select_note(n2).unwrap();
    assert_eq!(state.score().note(n2).unwrap().offset_ticks(), 0);
    state.nudge_selected_offset(PPQ / 4).unwrap();
    assert_eq!(state.score().note(n2).unwrap().offset_ticks(), PPQ / 4);
    state.undo().unwrap();
    assert_eq!(state.score().note(n2).unwrap().offset_ticks(), 0);

    // 空クリックは選択を外し、入力カーソルをその小節へ移す。
    let hit = state
        .select_at_page_point(measure_layout.x + 2.0, measure_layout.staff_tops[0])
        .unwrap();
    assert_eq!(hit, None);
    assert_eq!(state.selected_note(), None);
    assert!(state.cursor_tick() <= PPQ);
}

#[test]
fn measure_add_insert_remove_and_undo() {
    let mut state = ScoreEditorState::new_score_with("Measures", 2);
    assert_eq!(state.score().measure_count(), 2);
    let part_id = state.score().parts().next().unwrap().id();

    // 末尾追加は Undo 可能。
    let added = state.add_measure().unwrap();
    assert_eq!(state.score().measure_count(), 3);
    assert_eq!(state.layout().measures.len(), 3);
    state.undo().unwrap();
    assert_eq!(state.score().measure_count(), 2);
    assert!(state.score().measure(added).is_none());

    // カーソルの小節の直後へ挿入し、後続を繰り上げる。
    state.set_cursor_tick(0);
    let inserted = state.insert_measure_after_current().unwrap();
    assert_eq!(state.score().measure_count(), 3);
    let measures = state.score().measures_of_part(part_id);
    let indices: Vec<u32> = measures.iter().map(|m| m.index()).collect();
    let numbers: Vec<&str> = measures.iter().map(|m| m.number()).collect();
    assert_eq!(indices, vec![0, 1, 2]);
    assert_eq!(numbers, vec!["1", "2", "3"]);
    assert_eq!(state.score().measure(inserted).unwrap().index(), 1);

    // 小節を削除すると中の音符も消え、後続が繰り下がる。
    state.set_cursor_tick(PPQ * 4);
    state.set_input_duration(NoteType::Quarter, 0);
    let in_inserted = state.insert_pitch(Step::C, 4, None).unwrap();
    assert_eq!(
        state.score().note(in_inserted).unwrap().measure_id(),
        inserted
    );
    state.remove_measure(inserted).unwrap();
    assert_eq!(state.score().measure_count(), 2);
    assert!(state.score().note(in_inserted).is_none());
    let indices: Vec<u32> = state
        .score()
        .measures_of_part(part_id)
        .iter()
        .map(|m| m.index())
        .collect();
    assert_eq!(indices, vec![0, 1]);

    // 最後の 1 小節は削除できない。
    let mut single = ScoreEditorState::new_score_with("Single", 1);
    let only = single.score().measures().next().unwrap().id();
    assert!(single.remove_measure(only).is_err());
    assert_eq!(single.score().measure_count(), 1);
}

#[test]
fn copy_paste_at_cursor_and_undo() {
    let mut state = ScoreEditorState::new_score_with("Copy", 4);
    state.set_input_duration(NoteType::Quarter, 0);
    let src = state.insert_pitch(Step::E, 4, None).unwrap();
    state.select_note(src).unwrap();
    assert_eq!(state.copy_selected().unwrap(), src);
    assert!(state.has_clipboard());
    // カーソルを元の小節内（半拍位置）へ戻してから貼り付ける。
    state.set_cursor_tick(PPQ / 2);
    let pasted = state.paste_at_cursor().unwrap();
    assert_ne!(pasted, src);
    assert_eq!(state.selected_note(), Some(pasted));
    let pasted_note = state.score().note(pasted).unwrap();
    assert_eq!(pasted_note.midi_pitch(), Some(64));
    assert_eq!(pasted_note.offset_ticks(), PPQ / 2);
    assert_eq!(
        pasted_note.measure_id(),
        state.score().note(src).unwrap().measure_id()
    );
    assert_eq!(state.score().note_count(), 2);
    state.undo().unwrap();
    assert_eq!(state.score().note_count(), 1);
    assert!(state.score().note(pasted).is_none());

    // 空のクリップボードからは貼り付けできない。
    let mut empty = ScoreEditorState::new_score();
    assert!(empty.paste_at_cursor().is_err());
}

#[test]
fn view_pages_scroll_and_playback_follow() {
    let mut state = ScoreEditorState::new_score_with("Long", 24);
    state.set_layout_options(LayoutOptions {
        page_width: 420.0,
        page_height: 320.0,
        ..LayoutOptions::default()
    });
    assert!(
        state.layout().pages.len() > 1,
        "24 measures must paginate at small page size"
    );
    assert_eq!(state.view().page, 0);
    assert_ne!(state.next_page(), 0);
    state.set_view_page(usize::MAX);
    assert_eq!(state.view().page, state.layout().pages.len() - 1);
    assert_eq!(state.prev_page(), state.view().page);
    state.scroll_view_by(-1000.0, -1000.0);
    assert_eq!((state.view().scroll_x, state.view().scroll_y), (0.0, 0.0));
    state.scroll_view_by(120.0, 45.0);
    assert_eq!(
        (state.view().scroll_x, state.view().scroll_y),
        (120.0, 45.0)
    );
    state.zoom_view_by(2.0);
    assert_eq!(state.view().zoom, 2.0);

    // 再生追従: 末尾近くへ再生位置を進めると表示ページも追従する。
    state.set_view_page(0);
    state.play();
    let total = state.total_score_samples();
    state.set_playback_sample(SamplePos(total - 1));
    let cursor = state.playback_cursor();
    assert_eq!(state.view().page, cursor.page);
    assert!(state.view().page > 0);
    state.tick_playback(480);
    assert_eq!(state.view().page, state.playback_cursor().page);
}

#[test]
fn new_select_edit_undo_play_e2e_with_canvas_ops() {
    // 新規（小節数指定）→ クリック選択 → ドラッグ編集 → Undo → 再生カーソル。
    let mut state = ScoreEditorState::new_score_with("E2E", 8);
    assert_eq!(state.score().measure_count(), 8);
    state.set_input_duration(NoteType::Quarter, 0);
    let n1 = state.insert_pitch(Step::C, 4, None).unwrap();
    let anchor = state
        .layout()
        .notes
        .iter()
        .find(|n| n.note_id == n1)
        .unwrap()
        .clone();
    assert_eq!(
        state.select_at_page_point(anchor.x, anchor.y).unwrap(),
        Some(n1)
    );
    state.set_selected_pitch(Step::D, 4, None).unwrap();
    assert_eq!(state.score().note(n1).unwrap().midi_pitch(), Some(62));
    state.nudge_selected_offset(PPQ / 2).unwrap();
    assert_eq!(state.score().note(n1).unwrap().offset_ticks(), PPQ / 2);
    state.undo().unwrap();
    assert_eq!(state.score().note(n1).unwrap().offset_ticks(), 0);
    state.undo().unwrap();
    assert_eq!(state.score().note(n1).unwrap().midi_pitch(), Some(60));
    state.play();
    state.tick_playback(24_000);
    assert_eq!(state.playback_tick(), PPQ);
    assert_eq!(
        state.view().page,
        state.playback_cursor().page,
        "playback must keep the view on the cursor page"
    );
}

#[test]
fn multipart_create_edit_play_and_musicxml_roundtrip() {
    let mut state = ScoreEditorState::new_score_with("Orchestra", 4);
    assert_eq!(state.score().part_count(), 1);
    let piano = state.active_part().unwrap();
    let violin = state.add_part("Violin", Some("Vln."), 1).unwrap();
    let cello = state.add_part("Violoncello", Some("Vc."), 1).unwrap();
    assert_eq!(state.score().part_count(), 3);
    assert_eq!(state.active_part(), Some(cello));
    // パート名・略称の編集と Undo/Redo。
    state.set_part_name(violin, "Violin I").unwrap();
    assert_eq!(state.score().part(violin).unwrap().name(), "Violin I");
    state.undo().unwrap();
    assert_eq!(state.score().part(violin).unwrap().name(), "Violin");
    state.redo().unwrap();
    assert_eq!(state.score().part(violin).unwrap().name(), "Violin I");
    state
        .rename_part(cello, "Violoncello", Some("Vc.".to_string()))
        .unwrap();
    assert_eq!(
        state.score().part(cello).unwrap().abbreviation(),
        Some("Vc.")
    );
    // 一時パートの追加・削除・Undo（削除は 1 回の Undo で戻る）。
    let flute = state.add_part("Flute", Some("Fl."), 1).unwrap();
    assert_eq!(state.score().part_count(), 4);
    state.remove_part(flute).unwrap();
    assert_eq!(state.score().part_count(), 3);
    state.undo().unwrap();
    assert_eq!(state.score().part_count(), 4);
    assert!(state.score().part(flute).is_some());
    state.remove_part(flute).unwrap();
    assert_eq!(state.score().part_count(), 3);

    // パート別スタッフ: ピアノだけ 2 スタッフ、弦は 1 スタッフ。
    assert_eq!(state.score().part(piano).unwrap().staff_count(), 2);
    assert_eq!(state.score().part(violin).unwrap().staff_count(), 1);
    assert_eq!(state.score().part(cello).unwrap().staff_count(), 1);
    let layout = state.layout();
    assert_eq!(layout.measures.len(), 3 * 4);
    assert_eq!(layout.systems[0].parts.len(), 3);
    assert!(!layout.lines_of(LineKind::Bracket).is_empty());
    assert!(!layout.lines_of(LineKind::Brace).is_empty());
    assert_eq!(
        layout.texts_of(kss_score_layout::TextRole::PartName).len(),
        3
    );

    // 小節追加は全パート同時（1 回の Undo で戻る）。
    let added_measure = state.add_measure().unwrap();
    assert_eq!(state.score().measure_count(), 15);
    assert_eq!(state.layout().measures.len(), 15);
    state.undo().unwrap();
    assert_eq!(state.score().measure_count(), 12);
    assert!(state.score().measure(added_measure).is_none());

    // 各パートへ個別に音符を入力（ピアノはスタッフ 1/2）。
    state.set_input_duration(NoteType::Quarter, 0);
    state.set_active_part(piano).unwrap();
    state.set_cursor_tick(0);
    state.set_active_staff(1);
    let piano_rh = state.insert_pitch(Step::C, 4, None).unwrap();
    state.set_cursor_tick(0);
    state.set_active_staff(2);
    let piano_lh = state.insert_pitch(Step::C, 3, None).unwrap();
    state.set_active_part(violin).unwrap();
    state.set_cursor_tick(0);
    state.set_active_staff(1);
    let violin_note = state.insert_pitch(Step::G, 4, None).unwrap();
    state.set_active_part(cello).unwrap();
    state.set_cursor_tick(0);
    let cello_note = state.insert_pitch(Step::E, 3, None).unwrap();
    assert_eq!(state.score().note_count(), 4);
    assert_eq!(state.score().note(piano_rh).unwrap().staff(), 1);
    assert_eq!(state.score().note(piano_lh).unwrap().staff(), 2);
    // 選択→編集（音高）と Undo/Redo。
    state.select_note(violin_note).unwrap();
    assert_eq!(state.active_part(), Some(violin));
    state.set_selected_pitch(Step::A, 4, None).unwrap();
    assert_eq!(
        state.score().note(violin_note).unwrap().midi_pitch(),
        Some(69)
    );
    state.undo().unwrap();
    assert_eq!(
        state.score().note(violin_note).unwrap().midi_pitch(),
        Some(67)
    );
    state.redo().unwrap();
    assert_eq!(
        state.score().note(violin_note).unwrap().midi_pitch(),
        Some(69)
    );

    // レイアウト: パートごとの小節・音符位置。同時刻でもパート別に縦位置が異なる。
    let layout = state.layout();
    let note_part = |note_id: kss_score_model::ScoreNoteId| -> kss_score_model::PartId {
        let note = state.score().note(note_id).unwrap();
        state.score().measure(note.measure_id()).unwrap().part_id()
    };
    assert_eq!(note_part(piano_rh), piano);
    assert_eq!(note_part(piano_lh), piano);
    assert_eq!(note_part(violin_note), violin);
    assert_eq!(note_part(cello_note), cello);
    let lh_layout = layout.notes.iter().find(|n| n.note_id == piano_lh).unwrap();
    let rh_layout = layout.notes.iter().find(|n| n.note_id == piano_rh).unwrap();
    let vln_layout = layout
        .notes
        .iter()
        .find(|n| n.note_id == violin_note)
        .unwrap();
    assert_eq!(lh_layout.staff, 2);
    assert!((lh_layout.y - rh_layout.y).abs() > layout.options.staff_space);
    assert!(vln_layout.y > rh_layout.y);

    // マルチパート再生イベント（全パート・全音高が同時刻から鳴る）。
    let events = state.playback_events();
    let event_parts: std::collections::BTreeSet<_> = events.iter().map(|e| e.part_id).collect();
    assert!(event_parts.contains(&piano));
    assert!(event_parts.contains(&violin));
    assert!(event_parts.contains(&cello));
    let on_pitches: std::collections::BTreeSet<u8> = events
        .iter()
        .filter_map(|e| match e.kind {
            kss_score_model::PlaybackEventKind::NoteOn { pitch, .. } => Some(pitch),
            kss_score_model::PlaybackEventKind::NoteOff { .. } => None,
        })
        .collect();
    assert!(on_pitches.is_superset(&[60u8, 48, 69, 52].into_iter().collect()));
    state.set_playback_sample(SamplePos(0));
    let c0 = state.playback_cursor();
    state.set_playback_sample(SamplePos(24_000));
    let c1 = state.playback_cursor();
    assert_eq!(c0.tick, 0);
    assert_eq!(c1.tick, PPQ);
    assert!(c1.x > c0.x);

    // MusicXML 書き出し → 再取込で 3 パート・名称・略称・スタッフ数・音符が保たれる。
    let xml = state.export_musicxml();
    assert_eq!(xml.matches("<score-part id=").count(), 3);
    assert_eq!(xml.matches("<part id=").count(), 3);
    assert!(xml.contains("<part-name>Violin I</part-name>"));
    assert!(xml.contains("<part-abbreviation>Vc.</part-abbreviation>"));
    let mut imported = ScoreEditorState::new_score();
    let report = imported.import_musicxml(&xml).unwrap();
    assert!(report.unsupported_elements.is_empty(), "{report:?}");
    assert_eq!(imported.score().part_count(), 3);
    assert_eq!(imported.score().note_count(), 4);
    let imported_parts: Vec<_> = imported.score().parts().collect();
    assert_eq!(imported_parts[0].name(), "Piano");
    assert_eq!(imported_parts[0].staff_count(), 2);
    assert_eq!(imported_parts[1].name(), "Violin I");
    assert_eq!(imported_parts[1].abbreviation(), Some("Vln."));
    assert_eq!(imported_parts[2].name(), "Violoncello");
    assert_eq!(imported_parts[2].abbreviation(), Some("Vc."));
    assert_eq!(imported.score().measure_count(), 12);
    assert_eq!(imported.layout().measures.len(), 12);
    assert_eq!(imported.layout().systems[0].parts.len(), 3);
    assert!(!imported.layout().lines_of(LineKind::Bracket).is_empty());
    let reexported = imported.export_musicxml();
    let mut again = ScoreEditorState::new_score();
    let report2 = again.import_musicxml(&reexported).unwrap();
    assert!(report2.unsupported_elements.is_empty(), "{report2:?}");
    assert_eq!(again.score().part_count(), 3);
    assert_eq!(again.score().note_count(), 4);
}

fn plain() -> KeyModifiers {
    KeyModifiers::default()
}

#[test]
fn keyboard_note_input_mode_durations_rest_and_lyric_guard() {
    let mut state = ScoreEditorState::new_score_with("Keys", 4);
    state.set_input_duration(NoteType::Quarter, 0);
    // 音符入力モード OFF では文字キーは音符を入れない。
    assert!(!state.handle_score_key("c", plain()).unwrap());
    assert_eq!(state.score().note_count(), 0);
    // `n` でモード ON。以後は音名キーで入力できる。
    assert!(state.handle_score_key("n", plain()).unwrap());
    assert!(state.note_input_mode());
    assert!(state.handle_score_key("c", plain()).unwrap());
    assert!(
        state
            .handle_score_key(
                "f",
                KeyModifiers {
                    shift: true,
                    ..plain()
                }
            )
            .unwrap()
    );
    // 付点切替後に音符を入れると付点音価になる。
    assert!(state.handle_score_key(".", plain()).unwrap());
    assert_eq!(state.input_duration(), (NoteType::Quarter, 1));
    assert!(state.handle_score_key("e", plain()).unwrap());
    assert!(state.handle_score_key("r", plain()).unwrap());
    assert_eq!(state.score().note_count(), 4);
    let notes: Vec<_> = state.score().notes().collect();
    assert_eq!(notes[0].midi_pitch(), Some(60));
    assert_eq!(notes[1].midi_pitch(), Some(66), "Shift+F は F#");
    assert_eq!(notes[2].duration_ticks(), PPQ + PPQ / 2, "付点4分音符");
    assert!(notes[3].is_rest(), "`r` は休符");
    // 歌詞 IME 中はキー入力を一切受け付けない（IME との衝突回避）。
    let first = notes[0].id();
    state.select_note(first).unwrap();
    state.begin_lyric_input(None).unwrap();
    assert!(!state.handle_score_key("g", plain()).unwrap());
    assert!(!state.handle_score_key("escape", plain()).unwrap());
    assert_eq!(state.score().note_count(), 4);
    state.cancel_lyric_input();
    // Escape でモード OFF。
    assert!(state.handle_score_key("escape", plain()).unwrap());
    assert!(!state.note_input_mode());
    assert!(!state.handle_score_key("a", plain()).unwrap());
}

#[test]
fn tie_and_slur_toggle_with_undo() {
    let mut state = ScoreEditorState::new_score_with("TieSlur", 4);
    state.set_input_duration(NoteType::Quarter, 0);
    let n1 = state.insert_pitch(Step::C, 4, None).unwrap();
    let n2 = state.insert_pitch(Step::C, 4, None).unwrap();
    // タイ: n1 に開始、直後の同一音高 n2 に終了を付け、Undo で戻る。
    state.select_note(n1).unwrap();
    assert!(state.toggle_tie_selected().unwrap());
    assert!(state.score().note(n1).unwrap().tie_start());
    assert!(state.score().note(n2).unwrap().tie_stop());
    state.undo().unwrap();
    assert!(!state.score().note(n1).unwrap().tie_start());
    assert!(!state.score().note(n2).unwrap().tie_stop());
    state.redo().unwrap();
    assert!(state.score().note(n1).unwrap().tie_start());
    // スラー: 複数選択の最初と最後に開始／終了を付け、もう一度で外す。
    state.select_note(n1).unwrap();
    state.add_to_selection(n2).unwrap();
    assert!(state.toggle_slur_selected().unwrap());
    let sl1 = state.score().note(n1).unwrap().slurs().to_vec();
    let sl2 = state.score().note(n2).unwrap().slurs().to_vec();
    assert!(
        sl1.iter()
            .any(|s| s.kind == kss_score_model::SlurKind::Start),
        "{sl1:?}"
    );
    assert!(
        sl2.iter()
            .any(|s| s.kind == kss_score_model::SlurKind::Stop),
        "{sl2:?}"
    );
    state.undo().unwrap();
    assert!(state.score().note(n1).unwrap().slurs().is_empty());
    assert!(state.score().note(n2).unwrap().slurs().is_empty());
}

#[test]
fn multi_selection_rect_nudge_pitch_drag_delete_copy_paste() {
    let mut state = ScoreEditorState::new_score_with("Multi", 6);
    state.set_input_duration(NoteType::Quarter, 0);
    // 同一小節へ入れるため後ろから入れる（小節長は内容量基準のため）。
    state.set_cursor_tick(PPQ * 2);
    let n3 = state.insert_pitch(Step::E, 4, None).unwrap();
    state.set_cursor_tick(PPQ);
    let n2 = state.insert_pitch(Step::D, 4, None).unwrap();
    state.set_cursor_tick(0);
    let n1 = state.insert_pitch(Step::C, 4, None).unwrap();

    // 矩形選択で 3 件すべてを選択。
    let pos = |state: &ScoreEditorState, id: kss_score_model::ScoreNoteId| {
        state
            .layout()
            .notes
            .iter()
            .find(|n| n.note_id == id)
            .map(|n| (n.x, n.y))
            .unwrap()
    };
    let (x1, y1) = pos(&state, n1);
    let (x2, y2) = pos(&state, n2);
    let (x3, y3) = pos(&state, n3);
    let lo_x = x1.min(x2).min(x3) - 2.0;
    let hi_x = x1.max(x2).max(x3) + 2.0;
    let lo_y = y1.min(y2).min(y3) - 2.0;
    let hi_y = y1.max(y2).max(y3) + 2.0;
    let selected = state.select_notes_in_page_rect(lo_x, lo_y, hi_x, hi_y);
    assert_eq!(selected.len(), 3);
    assert_eq!(state.selected_notes().len(), 3);
    assert!(state.is_selected(n2));
    // Shift 相当のトグルで 1 件外す／戻す。
    state.toggle_selection(n2).unwrap();
    assert_eq!(state.selected_notes().len(), 2);
    state.toggle_selection(n2).unwrap();
    assert_eq!(state.selected_notes().len(), 3);

    // 横 nudge は全件へ一括（1 Undo 単位）。
    let before: Vec<i64> = [n1, n2, n3]
        .iter()
        .map(|id| state.score().note(*id).unwrap().offset_ticks())
        .collect();
    assert!(state.nudge_selected_offset(PPQ / 4).unwrap());
    for (i, id) in [n1, n2, n3].iter().enumerate() {
        assert_eq!(
            state.score().note(*id).unwrap().offset_ticks(),
            before[i] + PPQ / 4
        );
    }
    state.undo().unwrap();

    // 音高 nudge（段階）と半音移調。
    assert!(state.nudge_selected_pitch_steps(1).unwrap());
    let pitches: Vec<Option<u8>> = [n1, n2, n3]
        .iter()
        .map(|id| state.score().note(*id).unwrap().midi_pitch())
        .collect();
    assert_eq!(pitches, vec![Some(62), Some(64), Some(65)]);
    state.undo().unwrap();
    assert!(state.transpose_selected_semitones(-1).unwrap());
    let pitches: Vec<Option<u8>> = [n1, n2, n3]
        .iter()
        .map(|id| state.score().note(*id).unwrap().midi_pitch())
        .collect();
    assert_eq!(pitches, vec![Some(59), Some(61), Some(63)]);
    state.undo().unwrap();

    // 縦ドラッグ: primary の符頭から staff_space 上へドラッグすると 2 段階上がる。
    let primary = state.selected_note().unwrap();
    let anchor = pos(&state, primary);
    let sp = state.layout().options.staff_space;
    assert!(state.drag_selected_to_page_y(anchor.1 - sp).unwrap());
    assert_eq!(
        state.score().note(n1).unwrap().midi_pitch(),
        Some(64),
        "C4 -> E4"
    );
    assert_eq!(
        state.score().note(n3).unwrap().midi_pitch(),
        Some(67),
        "E4 -> G4"
    );
    state.undo().unwrap();
    assert_eq!(state.score().note(n1).unwrap().midi_pitch(), Some(60));

    // 複数コピー→貼付け（相対配置を保持し、1 Undo で戻る）。
    let count_before = state.score().note_count();
    state.copy_selected().unwrap();
    state.set_cursor_tick(0);
    let pasted = state.paste_selection().unwrap();
    assert_eq!(pasted.len(), 3);
    assert_eq!(state.score().note_count(), count_before + 3);
    assert_eq!(state.selected_notes().len(), 3);
    state.undo().unwrap();
    assert_eq!(state.score().note_count(), count_before);

    // 複数削除は 1 Undo で全件戻る。
    state.select_note(n1).unwrap();
    state.add_to_selection(n2).unwrap();
    state.add_to_selection(n3).unwrap();
    assert_eq!(state.delete_selected_notes().unwrap(), 3);
    assert_eq!(state.score().note_count(), count_before - 3);
    state.undo().unwrap();
    assert_eq!(state.score().note_count(), count_before);
}

#[test]
fn part_reorder_rename_and_musicxml_and_project_order() {
    let mut state = ScoreEditorState::new_score_with("Order", 2);
    let piano = state.score().parts().next().unwrap().id();
    let violin = state.add_part("Violin", Some("Vln."), 1).unwrap();
    let cello = state.add_part("Violoncello", Some("Vc."), 1).unwrap();
    let names = |s: &ScoreEditorState| -> Vec<String> {
        s.score().parts().map(|p| p.name().to_string()).collect()
    };
    assert_eq!(names(&state), vec!["Piano", "Violin", "Violoncello"]);
    // ピアノを下へ移動 → Violin, Piano, Violoncello（Undo/Redo 可）。
    assert!(state.move_part_down(piano).unwrap());
    assert_eq!(names(&state), vec!["Violin", "Piano", "Violoncello"]);
    assert_eq!(state.score().part_order(), &[violin, piano, cello][..]);
    state.undo().unwrap();
    assert_eq!(names(&state), vec!["Piano", "Violin", "Violoncello"]);
    state.redo().unwrap();
    assert_eq!(names(&state)[0], "Violin");
    // 先頭からの上移動と末尾の下移動は no-op。
    assert!(!state.move_part_up(violin).unwrap());
    assert!(!state.move_part_down(cello).unwrap());
    // MusicXML の part-list 順も並べ替えに従う。
    let xml = state.export_musicxml();
    let vln_pos = xml.find("<part-name>Violin</part-name>").unwrap();
    let pno_pos = xml.find("<part-name>Piano</part-name>").unwrap();
    assert!(vln_pos < pno_pos, "part-list order must follow reorder");
    // プロジェクト JSON の part_order も往復する。
    let json = kss_score_model::project::score_to_json_string(state.score()).unwrap();
    let loaded = kss_score_model::project::score_from_json_str(&json).unwrap();
    let loaded_names: Vec<String> = loaded.parts().map(|p| p.name().to_string()).collect();
    assert_eq!(loaded_names, vec!["Violin", "Piano", "Violoncello"]);
    let mut reimported = ScoreEditorState::new_score();
    reimported.import_musicxml(&xml).unwrap();
    assert_eq!(
        reimported
            .score()
            .parts()
            .map(|p| p.name())
            .collect::<Vec<_>>(),
        vec!["Violin", "Piano", "Violoncello"]
    );
}

#[test]
fn import_unsupported_elements_are_visible_in_state() {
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
    </measure>
  </part>
</score-partwise>"#;
    let mut state = ScoreEditorState::new_score();
    let report = state.import_musicxml(xml).unwrap();
    assert!(!report.unsupported_elements.is_empty());
    assert!(state.has_import_warnings());
    let lines = state.import_warning_lines();
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains("未対応要素"), "{lines:?}");
    assert!(lines[0].contains("harmony"), "{lines:?}");
    assert!(lines[0].contains("grace"), "{lines:?}");
    // 警告のない取込では空になる。
    let clean = state.export_musicxml();
    state.import_musicxml(&clean).unwrap();
    assert!(!state.has_import_warnings());
    assert!(state.import_warning_lines().is_empty());
}

#[test]
fn playback_cursor_at_tick_zero_is_after_clef_and_time_signature() {
    // 空の小節: 拍子記号の advance 右端 + staff_space より右から開始する。
    let state = ScoreEditorState::new_score();
    let cursor = state.playback_cursor();
    assert_eq!(cursor.tick, 0);
    let layout = state.layout();
    let first_measure = layout.measures[0].id;
    let attr_end = layout
        .glyphs
        .iter()
        .filter(|g| {
            g.measure == Some(first_measure)
                && matches!(
                    g.role,
                    GlyphRole::Clef | GlyphRole::KeySignature | GlyphRole::TimeSignature
                )
        })
        .map(|g| g.x + g.advance_px)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(attr_end.is_finite());
    let sp = layout.options.staff_space;
    let min_x = layout.measures[0].content_x.max(attr_end + sp);
    assert!(
        cursor.x >= min_x - 0.01,
        "tick0 cursor x={} must be >= content/attr_safe={} (attr_end={}, staff_space={})",
        cursor.x,
        min_x,
        attr_end,
        sp
    );
    eprintln!(
        "T42 cursor(empty): attr_end={attr_end:.2} content_x={:.2} cursor.x={:.2} staff_space={sp:.2}",
        layout.measures[0].content_x, cursor.x
    );

    // 音符がある場合も属性右端を侵さず、最初の音符位置より手前を優先する。
    let mut with_note = ScoreEditorState::new_score();
    with_note.set_input_duration(NoteType::Quarter, 0);
    let note_id = with_note.insert_pitch(Step::C, 4, None).unwrap();
    let cursor_n = with_note.playback_cursor();
    let layout_n = with_note.layout();
    let attr_end_n = layout_n
        .glyphs
        .iter()
        .filter(|g| {
            g.measure == Some(layout_n.measures[0].id)
                && matches!(
                    g.role,
                    GlyphRole::Clef | GlyphRole::KeySignature | GlyphRole::TimeSignature
                )
        })
        .map(|g| g.x + g.advance_px)
        .fold(f64::NEG_INFINITY, f64::max);
    let note = layout_n
        .notes
        .iter()
        .find(|n| n.note_id == note_id)
        .unwrap();
    let sp_n = layout_n.options.staff_space;
    assert!(
        cursor_n.x >= attr_end_n + sp_n - 0.01,
        "cursor with note x={} must be after attr_end+sp={}",
        cursor_n.x,
        attr_end_n + sp_n
    );
    assert!(
        cursor_n.x <= note.x + 0.01,
        "cursor with note x={} should prefer first note x={}",
        cursor_n.x,
        note.x
    );
    eprintln!(
        "T42 cursor(note): attr_end={attr_end_n:.2} cursor.x={:.2} note.x={:.2} staff_space={sp_n:.2}",
        cursor_n.x, note.x
    );
}
