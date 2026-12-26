//! プロジェクト保存/読込（実ファイル）の統合テスト。
//! 読込検証に失敗した場合は現在の編集が一切変わらないことを含む。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kss_app::ShellState;
use kss_app::project::project_to_json_string;
use kss_container_api::ProfileId;
use kss_container_daw::BitReductionParams;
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
fn daw_timeline_project_roundtrip_and_mix_reload_match() {
    use kss_core::SamplePos;
    use kss_engine::{AudioBuffer, decode_wav, encode_wav_pcm16};

    fn constant_wav(value: f32, frames: usize) -> Vec<u8> {
        let mut buf = AudioBuffer::new(48_000, 1, frames).unwrap();
        buf.samples_mut().fill(value);
        encode_wav_pcm16(&buf)
    }

    let dir = unique_dir("timeline");
    let mut state = ShellState::new(ProfileId::Daw).unwrap();
    {
        let daw = state.daw_state_mut().unwrap();
        let t1 = daw.add_track("Left").unwrap();
        daw.import_wav_bytes_into_track(
            t1,
            "left.wav",
            constant_wav(0.5, 200),
            None,
            SamplePos(1_000),
        )
        .unwrap();
        let r2 = daw
            .import_wav_new_track("right.wav", constant_wav(-0.25, 200), SamplePos(1_000))
            .unwrap();
        let t2 = daw.document().region(r2).unwrap().track_id();
        daw.set_track_mix(t1, -6.020_599_913_279_624, -1.0).unwrap();
        daw.set_track_mix(t2, 0.0, 1.0).unwrap();
        daw.set_master_gain(-6.020_599_913_279_624).unwrap();
    }
    let mix_before = state.daw_state().unwrap().mix_buffer().unwrap();
    let project_path = dir.join("timeline.kssproj");
    state.save_project_file(&project_path).unwrap();

    // 保存形式は v2 で、トラック mix / マスターが封筒に含まれる。
    let saved: Value =
        serde_json::from_str(&std::fs::read_to_string(&project_path).unwrap()).unwrap();
    assert_eq!(saved["version"], 2);
    assert_eq!(
        saved["daw_document"]["master"]["gain_db"],
        -6.020_599_913_279_624
    );

    let mut fresh = ShellState::new(ProfileId::Daw).unwrap();
    let report = fresh.load_project_file(&project_path).unwrap();
    assert_eq!(report.version, 2);
    // 読込後も各トラックの gain/pan が保持される。
    let tracks: Vec<(String, f64, f64)> = fresh
        .daw_state()
        .unwrap()
        .document()
        .tracks()
        .map(|t| (t.name().to_string(), t.gain_db(), t.pan()))
        .collect();
    assert!(
        tracks
            .iter()
            .any(|(n, g, p)| n == "Left" && *g == -6.020_599_913_279_624 && *p == -1.0),
        "{tracks:?}"
    );
    assert!(
        tracks
            .iter()
            .any(|(n, g, p)| n == "right" && *g == 0.0 && *p == 1.0),
        "{tracks:?}"
    );
    assert_eq!(fresh.daw_state().unwrap().timeline_regions().len(), 2);
    assert_eq!(
        fresh.daw_state().unwrap().master_gain_db(),
        -6.020_599_913_279_624
    );
    let mix_after = fresh.daw_state().unwrap().mix_buffer().unwrap();
    assert_eq!(mix_before.samples(), mix_after.samples());

    // Read back exported WAV: same length/channels and samples within quantization error.
    let wav_path = dir.join("mix.wav");
    fresh.export_daw_mix_file(&wav_path).unwrap();
    let decoded = decode_wav(&std::fs::read(&wav_path).unwrap()).unwrap();
    assert_eq!(decoded.frames(), mix_before.frames());
    assert_eq!(decoded.channels(), mix_before.channels());
    for f in [1_000usize, 1_050] {
        for ch in 0..2 {
            assert!(
                (decoded.sample(f, ch) - mix_before.sample(f, ch)).abs() < 2.0 / 32_768.0,
                "reloaded mix mismatch at {f} ch{ch}: {} vs {}",
                decoded.sample(f, ch),
                mix_before.sample(f, ch)
            );
        }
    }

    // Project reload keeps new edits + Undo working.
    let selected_before = fresh.daw_state().unwrap().selected_region().unwrap();
    let len_before = fresh
        .daw_state()
        .unwrap()
        .document()
        .region(selected_before)
        .unwrap()
        .length_samples();
    let new_region = fresh
        .daw_state_mut()
        .unwrap()
        .split_region(selected_before, SamplePos(1_050))
        .unwrap();
    assert!(
        fresh
            .daw_state()
            .unwrap()
            .document()
            .region(new_region)
            .is_some()
    );
    fresh.daw_state_mut().unwrap().undo().unwrap();
    assert_eq!(
        fresh
            .daw_state()
            .unwrap()
            .document()
            .region(selected_before)
            .unwrap()
            .length_samples(),
        len_before
    );
    let region_ids: Vec<_> = fresh
        .daw_state()
        .unwrap()
        .timeline_regions()
        .iter()
        .map(|r| r.id)
        .collect();
    assert!(
        region_ids
            .iter()
            .any(|id| *id == fresh.daw_state().unwrap().selected_region().unwrap())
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

fn write_sfz(dir: &Path, name: &str) -> PathBuf {
    let sfz = dir.join(name);
    std::fs::write(&sfz, "<region> sample=tone.wav lokey=0 hikey=127\n").unwrap();
    sfz
}

#[test]
fn v2_daw_settings_roundtrip_restores_sfz_bitred_and_plugin_state() {
    let dir = unique_dir("v2daw");
    let path = dir.join("v2.kssproj");
    let sfz = write_sfz(&dir, "inst.sfz");
    let expected_sfz = std::fs::canonicalize(&sfz).unwrap();

    let mut state = ShellState::new(ProfileId::Daw).unwrap();
    state.set_daw_sfz_file(&sfz).unwrap();
    let params = BitReductionParams {
        bit_depth: 4,
        target_sample_rate: 12_000,
    };
    state
        .daw_state_mut()
        .unwrap()
        .set_bit_reduction(Some(params))
        .unwrap();
    state.execute_command("daw.insert_plugin").unwrap();
    let plugin_id = state.daw_state().unwrap().plugin_chain()[0];
    state
        .daw_state_mut()
        .unwrap()
        .set_plugin_parameter(plugin_id, "gain_db", -6.0)
        .unwrap();
    let before_records = state.daw_state().unwrap().plugin_state_records_cached();
    assert_eq!(before_records.len(), 1);

    state.save_project_file(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["version"], 2);
    assert_eq!(value["daw_settings"]["bit_reduction"]["bit_depth"], 4);
    assert_eq!(value["daw_settings"]["plugins"][0]["id"], "mock.clap.gain");
    assert!(
        value["daw_settings"]["plugins"][0]["state_base64"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );

    // 保存→再起動想定→復元。
    let mut fresh = ShellState::new(ProfileId::Daw).unwrap();
    let report = fresh.load_project_file(&path).unwrap();
    assert_eq!(report.version, 2);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let daw = fresh.daw_state().unwrap();
    assert_eq!(daw.sfz_path(), Some(expected_sfz.as_path()));
    assert_eq!(daw.bit_reduction(), Some(params));
    assert_eq!(daw.plugin_chain().len(), 1);
    assert_eq!(daw.plugin_state_records_cached(), before_records);
    assert!(!fresh.is_dirty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn v2_retro_settings_roundtrip_restores_sfz_and_bitred() {
    let dir = unique_dir("v2retro");
    let path = dir.join("retro-v2.kssproj");
    let sfz = write_sfz(&dir, "retro.sfz");
    let expected_sfz = std::fs::canonicalize(&sfz).unwrap();

    let mut state = ShellState::new(ProfileId::Retro).unwrap();
    state.execute_command("retro.add_note").unwrap();
    state.set_retro_sfz_file(&sfz).unwrap();
    let params = BitReductionParams {
        bit_depth: 12,
        target_sample_rate: 8_000,
    };
    state
        .retro_state_mut()
        .unwrap()
        .set_bit_reduction(Some(params))
        .unwrap();
    state.save_project_file(&path).unwrap();

    let mut fresh = ShellState::new(ProfileId::Retro).unwrap();
    let report = fresh.load_project_file(&path).unwrap();
    assert_eq!(report.version, 2);
    let retro = fresh.retro_state().unwrap();
    assert_eq!(retro.sfz_path(), Some(expected_sfz.as_path()));
    assert_eq!(retro.bit_reduction(), Some(params));
    assert_eq!(retro.notes().len(), 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn v1_project_without_settings_still_loads() {
    let dir = unique_dir("v1compat");
    let path = dir.join("v1.kssproj");

    // v2 で保存したテキストを設定スロット無し・版 1 へ戻すと v1 として扱う。
    let mut state = ShellState::new(ProfileId::Daw).unwrap();
    state.execute_command("daw.add_note").unwrap();
    state.execute_command("daw.toggle_bit_reduction").unwrap();
    let mut value: Value = serde_json::from_str(&project_to_json_string(&state).unwrap()).unwrap();
    value["version"] = serde_json::json!(1);
    value.as_object_mut().unwrap().remove("daw_settings");
    value.as_object_mut().unwrap().remove("retro_settings");
    std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();

    let mut fresh = ShellState::new(ProfileId::Daw).unwrap();
    let report = fresh.load_project_file(&path).unwrap();
    assert_eq!(report.version, 1);
    assert_eq!(fresh.daw_state().unwrap().notes().len(), 1);
    // v1 には設定が無いため、現在の既定設定（ビット低減 OFF）が保持される。
    assert!(fresh.daw_state().unwrap().bit_reduction().is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn v2_invalid_settings_are_rejected_and_missing_sfz_only_warns() {
    let dir = unique_dir("v2invalid");
    let mut state = ShellState::new(ProfileId::Daw).unwrap();
    state.execute_command("daw.toggle_bit_reduction").unwrap();
    let before = state.daw_state().unwrap().bit_reduction();
    let text = project_to_json_string(&state).unwrap();

    // 範囲外のビット低減設定は検証で拒否され、現在の設定は保持される。
    let mut broken: Value = serde_json::from_str(&text).unwrap();
    broken["daw_settings"]["bit_reduction"]["bit_depth"] = serde_json::json!(99);
    let err = state
        .load_project_str(&serde_json::to_string(&broken).unwrap(), Some(&dir))
        .unwrap_err();
    assert!(err.contains("bit_reduction"), "{err}");
    assert_eq!(state.daw_state().unwrap().bit_reduction(), before);

    // 壊れたプラグイン状態 Base64 も拒否される。
    let mut broken2: Value = serde_json::from_str(&text).unwrap();
    broken2["daw_settings"]["plugins"] = serde_json::json!([{
        "id": "mock.clap.gain",
        "name": "Mock CLAP Gain",
        "format": "clap",
        "latency_samples": 0,
        "state_base64": "!!!not-base64!!!",
    }]);
    let err = state
        .load_project_str(&serde_json::to_string(&broken2).unwrap(), Some(&dir))
        .unwrap_err();
    assert!(err.contains("state_base64"), "{err}");
    assert!(state.daw_state().unwrap().plugin_chain().is_empty());

    // 存在しない SFZ パスは警告付きで読み込め、パス自体は保持される。
    let mut missing: Value = serde_json::from_str(&text).unwrap();
    missing["daw_settings"]["sfz_path"] = serde_json::json!("gone/missing.sfz");
    let report = state
        .load_project_str(&serde_json::to_string(&missing).unwrap(), Some(&dir))
        .unwrap();
    assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
    assert!(report.warnings[0].contains("SFZ"), "{:?}", report.warnings);
    assert_eq!(
        state.daw_state().unwrap().sfz_path(),
        Some(dir.join("gone/missing.sfz").as_path())
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn autosave_then_startup_recovery_restores_edits_as_unsaved() {
    let dir = unique_dir("autosave");
    let autosave_path = dir.join("autosave.kssproj");
    let project_path = dir.join("work.kssproj");

    let mut state = ShellState::new(ProfileId::Daw).unwrap();
    assert!(!state.is_dirty());
    state.enable_autosave(autosave_path.clone(), Duration::from_secs(60));
    state.execute_command("audio.trim_end").unwrap();
    assert!(state.is_dirty());
    let edited = state
        .audio_state()
        .unwrap()
        .selected_region_params()
        .unwrap();

    // 間隔前は保存されず、間隔を過ぎると自動保存される。
    let t0 = Instant::now();
    assert!(!state.autosave_if_due_at(t0).unwrap());
    assert!(!autosave_path.exists());
    assert!(
        state
            .autosave_if_due_at(t0 + Duration::from_secs(61))
            .unwrap()
    );
    assert!(autosave_path.exists());
    assert!(state.last_autosave_at().is_some());
    // 自動保存は明示保存ではないので、まだ未保存扱い。
    assert!(state.is_dirty());

    // 再起動想定: 新しいシェルから自動保存を復旧する。
    let mut fresh = ShellState::new(ProfileId::Daw).unwrap();
    fresh.set_autosave_path(Some(autosave_path.clone()));
    let report = fresh.recover_autosave_if_present().unwrap();
    assert!(report.is_some());
    assert_eq!(
        fresh.audio_state().unwrap().selected_region_params(),
        Some(edited)
    );
    assert!(fresh.is_dirty());
    assert!(fresh.needs_unsaved_confirmation());

    // 明示保存すると未保存が解消し、自動保存コピーは消える。
    fresh.save_project_file(&project_path).unwrap();
    assert!(!fresh.is_dirty());
    assert!(!autosave_path.exists());
    assert_eq!(fresh.project_path(), Some(project_path.as_path()));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unsaved_confirmation_blocks_exit_until_saved_or_discarded() {
    let dir = unique_dir("exitconfirm");
    let autosave_path = dir.join("autosave.kssproj");
    let project_path = dir.join("work.kssproj");

    let mut state = ShellState::new(ProfileId::Daw).unwrap();
    state.enable_autosave(autosave_path.clone(), Duration::from_secs(0));
    // クリーンな状態ではそのまま終了できる。
    assert!(state.should_allow_window_close());
    assert!(!state.exit_confirmation_pending());

    state.execute_command("audio.apply_fade").unwrap();
    assert!(state.needs_unsaved_confirmation());
    assert!(!state.should_allow_window_close());
    assert!(state.exit_confirmation_pending());
    // 間隔 0 の自動保存は編集直後に書かれるが、未保存確認は解消しない。
    assert!(autosave_path.exists());

    state.cancel_exit();
    assert!(!state.exit_confirmation_pending());
    assert!(state.needs_unsaved_confirmation());

    // 保存して終了する経路。
    state.save_project_file(&project_path).unwrap();
    assert!(!state.is_dirty());
    assert!(state.should_allow_window_close());

    // 破棄して終了する経路では自動保存コピーが削除される。
    state.execute_command("audio.trim_end").unwrap();
    assert!(autosave_path.exists());
    assert!(!state.should_allow_window_close());
    state.confirm_exit_discard().unwrap();
    assert!(!autosave_path.exists());
    assert!(state.should_allow_window_close());

    let _ = std::fs::remove_dir_all(&dir);
}
