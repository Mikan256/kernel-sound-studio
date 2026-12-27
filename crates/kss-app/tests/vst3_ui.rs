use std::path::PathBuf;

use kss_app::{ShellState, project::project_to_json_string};
use kss_container_api::ProfileId;

fn vst3_ready() -> Option<PathBuf> {
    let plugin = std::env::var_os("KSS_VST3_PLUGIN").map(PathBuf::from)?;
    if !plugin.exists() {
        return None;
    }
    let worker = std::env::var_os("KSS_VST3_WORKER")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../native/vst3-worker/kss-vst3-worker")
        });
    if !worker.is_file() {
        return None;
    }
    Some(plugin)
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "kss-t41-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn vst3_parameter_program_preset_editor_and_project_flow_or_skips() {
    let Some(plugin) = vst3_ready() else {
        eprintln!("SKIP vst3 ui flow: KSS_VST3_PLUGIN または KSS_VST3_WORKER が利用できません");
        return;
    };
    // テストは一時ディレクトリを明示注入する（KSS_PRESET_DIR と同じ *_in API を通る）。
    let preset_dir = temp_dir("presets");

    let result = (|| -> Result<(), String> {
        let mut state = ShellState::new(ProfileId::Daw).map_err(|e| e.to_string())?;
        state.set_vst3_plugin_path(plugin.to_string_lossy());
        state
            .execute_command("daw.insert_vst3_plugin")
            .map_err(|e| format!("insert vst3: {e}"))?;
        let id = *state
            .daw_state()
            .and_then(|d| d.plugin_chain().last())
            .ok_or("plugin chain missing after VST3 insert")?;

        // パラメータ列挙・表示文字列・値変更（sfizz.vst3 は 2625 件）。
        let params = state
            .plugin_parameter_list(id)
            .map_err(|e| format!("list parameters: {e}"))?;
        assert!(
            params.len() > 100,
            "expected many sfizz parameters, got {}",
            params.len()
        );
        let param = params
            .iter()
            .find(|p| {
                !p.is_read_only()
                    && !p.is_hidden()
                    && !p.is_program_change()
                    && !p.is_bypass()
                    && p.step_count <= 0
            })
            .or_else(|| {
                params
                    .iter()
                    .find(|p| !p.is_hidden() && !p.is_program_change() && !p.is_bypass())
            })
            .ok_or("no editable parameter found")?
            .clone();
        let display0 = state
            .plugin_parameter_string(id, param.id)
            .map_err(|e| format!("parameter string: {e}"))?;
        let set_msg = state
            .set_plugin_parameter_by_id(id, param.id, 0.25)
            .map_err(|e| format!("set parameter: {e}"))?;
        assert!(set_msg.contains("0.250"), "{set_msg}");
        let params_after = state
            .plugin_parameter_list(id)
            .map_err(|e| format!("list parameters after set: {e}"))?;
        let updated = params_after
            .iter()
            .find(|p| p.id == param.id)
            .ok_or("parameter missing after set")?;
        assert!(
            (updated.current_normalized - 0.25).abs() < 0.06,
            "parameter normalized value not updated: {} ({display0:?} -> {:?})",
            updated.current_normalized,
            state.plugin_parameter_string(id, param.id).ok()
        );

        // プログラム/ユニット（sfizz.vst3 は 16 lists x 128 programs）。
        let programs = state
            .plugin_program_list(id)
            .map_err(|e| format!("list programs: {e}"))?;
        assert!(
            !programs.lists.is_empty(),
            "sfizz must expose program lists"
        );
        let first_list = &programs.lists[0];
        assert!(!first_list.programs.is_empty());
        let sel_msg = state
            .select_plugin_program(id, first_list.id, 3)
            .map_err(|e| format!("select program: {e}"))?;
        assert!(sel_msg.contains("index=3"), "{sel_msg}");

        // ユーザープリセット: 現在状態を保存→変更→読込で復元→削除。
        // パラメータを 0.7 に変えてから、保存済み（0.25）を読み込む。
        state
            .set_plugin_parameter_by_id(id, param.id, 0.7)
            .map_err(|e| format!("set parameter 0.7: {e}"))?;
        let save_msg = state
            .save_current_preset_in(&preset_dir, "T41 Preset")
            .map_err(|e| format!("save preset (before mutate): {e}"))?;
        assert!(save_msg.contains("T41 Preset"), "{save_msg}");
        // 保存後に 0.1 へ変更し、プリセット読込で 0.7 に戻ることを確認。
        state
            .set_plugin_parameter_by_id(id, param.id, 0.1)
            .map_err(|e| format!("set parameter 0.1: {e}"))?;
        let load_msg = state
            .load_plugin_preset_in(&preset_dir, "T41 Preset")
            .map_err(|e| format!("load preset: {e}"))?;
        assert!(load_msg.contains("T41 Preset"), "{load_msg}");
        let presets_file = preset_dir.join("presets.json");
        let saved_value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&presets_file).unwrap()).unwrap();
        let saved_bytes = kss_core::hash::base64_decode(
            saved_value.as_array().unwrap()[0]["state_base64"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert!(!saved_bytes.is_empty());
        let restored_bytes = state
            .daw_state()
            .unwrap()
            .plugin_host()
            .last_saved_state(id)
            .unwrap()
            .to_vec();
        assert_eq!(
            restored_bytes, saved_bytes,
            "preset load did not restore the saved plugin state bytes"
        );
        let presets_file = preset_dir.join("presets.json");
        assert!(
            presets_file.is_file(),
            "preset file not created at {}",
            presets_file.display()
        );
        let raw = std::fs::read_to_string(&presets_file).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed.as_array().unwrap()[0]["format"], "vst3");
        assert_eq!(
            parsed.as_array().unwrap()[0]["plugin_id"],
            std::fs::canonicalize(&plugin)
                .unwrap()
                .to_string_lossy()
                .as_ref()
        );
        let del_msg = state
            .delete_plugin_preset_in(&preset_dir, "T41 Preset")
            .map_err(|e| format!("delete preset: {e}"))?;
        assert!(del_msg.contains("削除"), "{del_msg}");
        assert!(
            state
                .load_plugin_preset_in(&preset_dir, "T41 Preset")
                .unwrap_err()
                .contains("見つかりません")
        );

        // 破損プリセットファイルは明示エラーで、編集状態を壊さない。
        std::fs::write(&presets_file, "{not valid json").unwrap();
        let corrupt_err = state
            .save_current_preset_in(&preset_dir, "Broken")
            .unwrap_err();
        assert!(corrupt_err.contains("破損"), "{corrupt_err}");
        assert_eq!(state.daw_state().unwrap().plugin_chain().len(), 1);
        std::fs::remove_file(&presets_file).unwrap();

        // エディタ開閉: DISPLAY があれば実 X11 ウィンドウ、なければ明確なエラー。
        let display_available = std::env::var("DISPLAY").is_ok_and(|d| !d.trim().is_empty());
        if display_available {
            let window = state
                .open_plugin_editor(id)
                .map_err(|e| format!("open editor with DISPLAY: {e}"))?;
            assert!(window != 0);
            assert_eq!(state.editor_window(id), Some(window));
            let close_res = state.close_plugin_editor(id);
            assert!(close_res.is_ok(), "close editor: {close_res:?}");
            assert_eq!(state.editor_window(id), None);
        }
        // DISPLAY 未設定相当は明示エラー（Wayland ネイティブ非対応）。
        let err = state.open_plugin_editor_with_display(id, None).unwrap_err();
        assert!(err.contains("DISPLAY"), "{err}");

        // プロジェクト v2 往復（VST3 プラグイン＋状態）。
        state.execute_command("daw.save_plugin_state").unwrap();
        let text = project_to_json_string(&state).map_err(|e| e.to_string())?;
        let mut fresh = ShellState::new(ProfileId::Daw).map_err(|e| e.to_string())?;
        fresh
            .load_project_str(&text, Some(&preset_dir))
            .map_err(|e| e.to_string())?;
        let chain = fresh.daw_state().unwrap().plugin_chain().to_vec();
        assert_eq!(chain.len(), 1);
        let fresh_desc = fresh
            .daw_state()
            .unwrap()
            .plugin_host()
            .descriptor(chain[0])
            .cloned()
            .ok_or("VST3 descriptor missing after project reload")?;
        assert_eq!(fresh_desc.format, kss_container_daw::PluginFormat::Vst3);
        let fresh_params = fresh
            .plugin_parameter_list(chain[0])
            .map_err(|e| format!("fresh list parameters: {e}"))?;
        assert!(fresh_params.len() > 100);

        // Linux バンドル正規化: 内部 .so を選んだ場合に祖先 .vst3 ディレクトリへ寄せる。
        let canonical = std::fs::canonicalize(&plugin).unwrap();
        assert_eq!(kss_app::normalize_vst3_selection(&canonical), canonical);
        if canonical.extension().is_some_and(|e| e == "vst3")
            && let Ok(entries) = std::fs::read_dir(&canonical)
        {
            let so = entries.flatten().map(|e| e.path()).find(|p| {
                p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("so"))
            });
            if let Some(so) = so {
                assert_eq!(kss_app::normalize_vst3_selection(&so), canonical);
            }
        }
        Ok(())
    })();

    let _ = std::fs::remove_dir_all(&preset_dir);
    if let Err(e) = result {
        panic!("{e}");
    }
}
