//! プロジェクト保存/読込（実ファイル）の統合テスト。
//! 読込検証に失敗した場合は現在の編集が一切変わらないことを含む。

use std::path::PathBuf;

use kss_app::ShellState;
use kss_app::project::project_to_json_string;
use kss_container_api::ProfileId;
use kss_score_model::{NoteType, Step};
use serde_json::Value;

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kss-app-project-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn flip_first_base64_char(s: &str) -> String {
    let first = s.chars().next().unwrap();
    let replacement = if first == 'A' { 'B' } else { 'A' };
    format!("{replacement}{}", &s[first.len_utf8()..])
}

#[test]
fn daw_project_file_roundtrip_preserves_semantics_and_undo() {
    let dir = unique_dir("daw");
    let path = dir.join("test.kssproj");

    let mut state = ShellState::new(ProfileId::Daw).unwrap();
    state.execute_command("audio.trim_end").unwrap();
    state.execute_command("audio.apply_fade").unwrap();
    let before = state
        .audio_state()
        .unwrap()
        .selected_region_params()
        .unwrap();
    assert!(before.fade_in_samples > 0);

    state.save_project_file(&path).unwrap();
    assert!(path.exists());

    let mut fresh = ShellState::new(ProfileId::Daw).unwrap();
    let report = fresh.load_project_file(&path).unwrap();
    assert!(report.media_count >= 1, "{report:?}");
    assert!(report.document_title.is_some());
    let after = fresh
        .audio_state()
        .unwrap()
        .selected_region_params()
        .unwrap();
    assert_eq!(before, after);

    // 読込後の新規編集＋Undo が正常に効く。
    fresh.execute_command("audio.trim_end").unwrap();
    fresh.execute_command("audio.undo").unwrap();
    assert_eq!(
        fresh.audio_state().unwrap().selected_region_params(),
        Some(before)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn external_media_reference_is_resolved_and_verified() {
    let dir = unique_dir("external");
    let state = ShellState::new(ProfileId::Daw).unwrap();
    let before = state
        .audio_state()
        .unwrap()
        .selected_region_params()
        .unwrap();

    // 元メディアバイト列を外部ファイルへ出し、埋め込みを外したプロジェクトを作る。
    let doc = state.audio_state().unwrap().document();
    let media_id = doc.media_store().ids().next().unwrap();
    let external_path = dir.join("original.wav");
    std::fs::write(&external_path, doc.media_store().bytes(media_id).unwrap()).unwrap();

    let mut value: Value = serde_json::from_str(&project_to_json_string(&state).unwrap()).unwrap();
    value["document"]["media"][0]
        .as_object_mut()
        .unwrap()
        .remove("data_base64");
    value["document"]["media"][0]["source_path"] =
        serde_json::json!(external_path.to_string_lossy());
    let text = serde_json::to_string_pretty(&value).unwrap();

    let mut fresh = ShellState::new(ProfileId::Daw).unwrap();
    fresh.load_project_str(&text, Some(&dir)).unwrap();
    assert_eq!(
        fresh.audio_state().unwrap().selected_region_params(),
        Some(before)
    );

    // 参照先が存在しなければ読込失敗し、現状態は変わらない。
    let mut broken: Value = serde_json::from_str(&text).unwrap();
    broken["document"]["media"][0]["source_path"] =
        serde_json::json!(dir.join("missing.wav").to_string_lossy());
    let text2 = serde_json::to_string_pretty(&broken).unwrap();
    let fresh_params = fresh.audio_state().unwrap().selected_region_params();
    let err = fresh.load_project_str(&text2, Some(&dir)).unwrap_err();
    assert!(err.contains("読み取れません"), "{err}");
    assert_eq!(
        fresh.audio_state().unwrap().selected_region_params(),
        fresh_params
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn corrupt_project_load_keeps_current_state() {
    let dir = unique_dir("corrupt");
    let mut state = ShellState::new(ProfileId::Daw).unwrap();
    let before = state
        .audio_state()
        .unwrap()
        .selected_region_params()
        .unwrap();

    // 壊れた JSON。
    let garbage = dir.join("garbage.kssproj");
    std::fs::write(&garbage, b"this is not json").unwrap();
    assert!(state.load_project_file(&garbage).is_err());
    assert_eq!(
        state.audio_state().unwrap().selected_region_params(),
        Some(before)
    );

    // 未対応バージョン。
    let mut value: Value = serde_json::from_str(&project_to_json_string(&state).unwrap()).unwrap();
    value["version"] = serde_json::json!(999);
    let err = state
        .load_project_str(&serde_json::to_string(&value).unwrap(), None)
        .unwrap_err();
    assert!(err.contains("版"), "{err}");
    assert_eq!(
        state.audio_state().unwrap().selected_region_params(),
        Some(before)
    );

    // メディア改ざん（ハッシュ不一致）。
    let mut value: Value = serde_json::from_str(&project_to_json_string(&state).unwrap()).unwrap();
    let data = value["document"]["media"][0]["data_base64"]
        .as_str()
        .unwrap()
        .to_string();
    value["document"]["media"][0]["data_base64"] = serde_json::json!(flip_first_base64_char(&data));
    let err = state
        .load_project_str(&serde_json::to_string(&value).unwrap(), None)
        .unwrap_err();
    assert!(err.contains("hash mismatch"), "{err}");
    assert_eq!(
        state.audio_state().unwrap().selected_region_params(),
        Some(before)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn score_project_file_roundtrip_and_cross_profile_open() {
    let dir = unique_dir("score");
    let path = dir.join("score.kssproj");

    let mut state = ShellState::new(ProfileId::Score).unwrap();
    {
        let score = state.score_state_mut().unwrap();
        score.set_input_duration(NoteType::Quarter, 0);
        score.insert_pitch(Step::C, 4, None).unwrap();
        score.insert_pitch(Step::E, 4, None).unwrap();
    }
    state.save_project_file(&path).unwrap();

    let mut fresh = ShellState::new(ProfileId::Score).unwrap();
    let report = fresh.load_project_file(&path).unwrap();
    assert!(report.score_title.is_some());
    let score = fresh.score_state().unwrap();
    assert_eq!(score.score().note_count(), 2);
    let pitches: Vec<u8> = score
        .score()
        .notes()
        .filter_map(|n| n.midi_pitch())
        .collect();
    assert_eq!(pitches, vec![60, 64]);

    // 読込後の編集＋Undo。
    {
        let score = fresh.score_state_mut().unwrap();
        score.insert_pitch(Step::G, 4, None).unwrap();
        assert_eq!(score.score().note_count(), 3);
        score.undo().unwrap();
        assert_eq!(score.score().note_count(), 2);
    }

    // DAW プロファイルから譜面プロジェクトを開くと Score へ切り替わる。
    let mut daw = ShellState::new(ProfileId::Daw).unwrap();
    daw.load_project_file(&path).unwrap();
    assert_eq!(daw.profile(), Some(ProfileId::Score));
    assert_eq!(daw.score_state().unwrap().score().note_count(), 2);

    let _ = std::fs::remove_dir_all(dir);
}
