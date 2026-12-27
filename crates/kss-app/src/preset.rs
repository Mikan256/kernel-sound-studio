//! ユーザープリセット（プラグイン状態の名前付き保存）I/O。
//!
//! 保存先は `KSS_PRESET_DIR`（テスト・上書き用）、無ければ XDG data 配下
//! `$XDG_DATA_HOME/kernel-sound-studio/presets`、さらに `$HOME/.local/share/...`、
//! 最終フォールバックは一時ディレクトリ。形式は `presets.json` の JSON 配列で、
//! 1 件ごとに plugin ID / plugin 名 / format / Base64 state / 作成日時（UTC）を持つ。
//! 破損ファイルは明示エラーにし、保存/削除で既存内容を壊さない。

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

/// 1 件のユーザープリセット。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginPreset {
    pub name: String,
    pub plugin_id: String,
    pub plugin_name: String,
    pub format: String,
    pub state_base64: String,
    /// RFC3339 風の UTC 日時文字列（秒精度）。
    pub created_at: String,
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn format_utc(timestamp: u64) -> String {
    let days = (timestamp / 86_400) as i64;
    let secs_of_day = timestamp % 86_400;
    // Howard Hinnant civil_from_days
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    let h = secs_of_day / 3600;
    let min = (secs_of_day % 3600) / 60;
    let sec = secs_of_day % 60;
    format!("{year:04}-{m:02}-{d:02} {h:02}:{min:02}:{sec:02} UTC")
}

fn resolve_preset_dir(
    override_dir: Option<&Path>,
    xdg: Option<&Path>,
    home: Option<&Path>,
    temp: &Path,
) -> PathBuf {
    if let Some(dir) = override_dir.filter(|p| !p.as_os_str().is_empty()) {
        return dir.to_path_buf();
    }
    if let Some(xdg) = xdg.filter(|p| !p.as_os_str().is_empty()) {
        return xdg.join("kernel-sound-studio").join("presets");
    }
    if let Some(home) = home.filter(|p| !p.as_os_str().is_empty()) {
        return home
            .join(".local")
            .join("share")
            .join("kernel-sound-studio")
            .join("presets");
    }
    temp.join("kernel-sound-studio-presets")
}

/// プリセット保存ディレクトリ（環境変数 `KSS_PRESET_DIR` を優先）。
pub fn preset_dir() -> PathBuf {
    let override_dir = std::env::var_os("KSS_PRESET_DIR").map(PathBuf::from);
    let xdg = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    resolve_preset_dir(
        override_dir.as_deref(),
        xdg.as_deref(),
        home.as_deref(),
        &std::env::temp_dir(),
    )
}

fn preset_file_in(dir: &Path) -> PathBuf {
    dir.join("presets.json")
}

fn parse_preset_value(v: &Value) -> Result<PluginPreset, String> {
    let obj = v
        .as_object()
        .ok_or_else(|| "プリセット要素がオブジェクトではありません".to_string())?;
    let get_str = |key: &str| -> Result<String, String> {
        obj.get(key)
            .and_then(|x| x.as_str())
            .map(str::to_string)
            .ok_or_else(|| format!("プリセットに必須文字列 {key} がありません"))
    };
    Ok(PluginPreset {
        name: get_str("name")?,
        plugin_id: get_str("plugin_id")?,
        plugin_name: get_str("plugin_name")?,
        format: get_str("format")?,
        state_base64: get_str("state_base64")?,
        created_at: get_str("created_at")?,
    })
}

/// 指定ディレクトリのプリセット一覧を読む。破損はエラー（呼び出し側は状態を保持）。
pub fn list_presets_in(dir: &Path) -> Result<Vec<PluginPreset>, String> {
    let path = preset_file_in(dir);
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw = std::fs::read_to_string(&path)
        .map_err(|e| format!("プリセットファイルを読めません（{}）: {e}", path.display()))?;
    let value: Value = serde_json::from_str(&raw).map_err(|e| {
        format!(
            "プリセットファイルが破損しています（{}）: {e}",
            path.display()
        )
    })?;
    let arr = value.as_array().ok_or_else(|| {
        format!(
            "プリセットファイル形式が不正です（配列ではありません）: {}",
            path.display()
        )
    })?;
    arr.iter().map(parse_preset_value).collect()
}

fn write_presets_in(dir: &Path, presets: &[PluginPreset]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| {
        format!(
            "プリセットディレクトリを作成できません（{}）: {e}",
            dir.display()
        )
    })?;
    let arr: Vec<Value> = presets
        .iter()
        .map(|p| {
            json!({
                "name": p.name,
                "plugin_id": p.plugin_id,
                "plugin_name": p.plugin_name,
                "format": p.format,
                "state_base64": p.state_base64,
                "created_at": p.created_at,
            })
        })
        .collect();
    let path = preset_file_in(dir);
    let tmp = dir.join(format!(
        ".presets.json.tmp-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let text = serde_json::to_string_pretty(&arr)
        .map_err(|e| format!("プリセットの JSON 変換に失敗: {e}"))?;
    std::fs::write(&tmp, text).map_err(|e| {
        format!(
            "プリセット一時ファイルを書けません（{}）: {e}",
            tmp.display()
        )
    })?;
    if let Err(e) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!(
            "プリセットファイルを保存できません（{}）: {e}",
            path.display()
        ));
    }
    Ok(())
}

/// 指定ディレクトリへプリセットを保存（同一 plugin_id + name は更新）。
/// 既存ファイルが破損している場合は上書きせずエラーを返す。
pub fn save_preset_in(dir: &Path, preset: &PluginPreset) -> Result<(), String> {
    let mut list = list_presets_in(dir)?;
    if let Some(pos) = list
        .iter()
        .position(|p| p.plugin_id == preset.plugin_id && p.name == preset.name)
    {
        list[pos] = preset.clone();
    } else {
        list.push(preset.clone());
    }
    write_presets_in(dir, &list)
}

/// 指定ディレクトリから plugin_id + name のプリセットを削除（見つからなければ false）。
pub fn delete_preset_in(dir: &Path, plugin_id: &str, name: &str) -> Result<bool, String> {
    let mut list = list_presets_in(dir)?;
    let before = list.len();
    list.retain(|p| !(p.plugin_id == plugin_id && p.name == name));
    if list.len() == before {
        return Ok(false);
    }
    write_presets_in(dir, &list)?;
    Ok(true)
}

/// 環境変数/XDG の既定保存先を使う一覧取得。
pub fn list_presets() -> Result<Vec<PluginPreset>, String> {
    list_presets_in(&preset_dir())
}

/// 作成日時の現在 UTC 文字列。
pub fn now_timestamp() -> String {
    format_utc(now_unix())
}

/// 環境変数/XDG の既定保存先へ保存。
pub fn save_preset(preset: &PluginPreset) -> Result<(), String> {
    save_preset_in(&preset_dir(), preset)
}

/// 環境変数/XDG の既定保存先から削除。
pub fn delete_preset(plugin_id: &str, name: &str) -> Result<bool, String> {
    delete_preset_in(&preset_dir(), plugin_id, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "kss-preset-test-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn sample(name: &str, id: &str) -> PluginPreset {
        PluginPreset {
            name: name.into(),
            plugin_id: id.into(),
            plugin_name: "sfizz".into(),
            format: "vst3".into(),
            state_base64: "QUJD".into(),
            created_at: format_utc(1_700_000_000),
        }
    }

    #[test]
    fn preset_roundtrip_update_delete_uses_directory() {
        let dir = temp_dir("roundtrip");
        assert!(list_presets_in(&dir).unwrap().is_empty());
        save_preset_in(&dir, &sample("Warm Pad", "/a/sfizz.vst3")).unwrap();
        save_preset_in(&dir, &sample("Bright", "/a/sfizz.vst3")).unwrap();
        assert_eq!(list_presets_in(&dir).unwrap().len(), 2);
        let mut updated = sample("Warm Pad", "/a/sfizz.vst3");
        updated.state_base64 = "WFla".into();
        save_preset_in(&dir, &updated).unwrap();
        let list = list_presets_in(&dir).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(
            list.iter()
                .find(|p| p.name == "Warm Pad")
                .unwrap()
                .state_base64,
            "WFla"
        );
        assert!(delete_preset_in(&dir, "/a/sfizz.vst3", "Bright").unwrap());
        assert!(!delete_preset_in(&dir, "/a/sfizz.vst3", "Bright").unwrap());
        assert_eq!(list_presets_in(&dir).unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preset_corruption_is_explicit_error_and_not_overwritten() {
        let dir = temp_dir("corrupt");
        std::fs::create_dir_all(&dir).unwrap();
        let path = preset_file_in(&dir);
        std::fs::write(&path, "{broken json").unwrap();
        let err = list_presets_in(&dir).unwrap_err();
        assert!(err.contains("破損"), "{err}");
        let save_err = save_preset_in(&dir, &sample("X", "/a/sfizz.vst3")).unwrap_err();
        assert!(save_err.contains("破損"), "{save_err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{broken json");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preset_dir_resolution_prefers_override_then_xdg_then_home() {
        let override_dir = Path::new("/override/presets");
        let xdg = Path::new("/xdg");
        let home = Path::new("/home/user");
        let temp = Path::new("/tmp/fallback");
        assert_eq!(
            resolve_preset_dir(Some(override_dir), Some(xdg), Some(home), temp),
            override_dir
        );
        assert_eq!(
            resolve_preset_dir(None, Some(xdg), Some(home), temp),
            xdg.join("kernel-sound-studio").join("presets")
        );
        assert_eq!(
            resolve_preset_dir(None, None, Some(home), temp),
            home.join(".local/share/kernel-sound-studio/presets")
        );
        assert_eq!(
            resolve_preset_dir(None, None, None, temp),
            temp.join("kernel-sound-studio-presets")
        );
    }
}
