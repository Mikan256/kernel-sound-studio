//! プロジェクトファイル（JSON、版付き）の保存・読込と、実ファイル入出力の窓口。
//!
//! 形式: `{format:"kss-project", version:1, document, daw_document, retro_document, score}`。
//! 各スロットは `kss-core` / `kss-score-model` の版付き JSON で、無効な
//! スロットは `null`。メディアはハッシュ参照＋埋め込みバイト列で保持する。
//!
//! 読込は「JSON 解析 → 外部メディア解決 → 全ドキュメントの参照整合性・
//! ハッシュ検証 → プロファイル整合確認」をすべて通った後にだけ現在の状態を
//! 差し替える。途中失敗時は現在の編集を一切変更しない（データ消失の防止）。
//! 保存は原子的書き込みで行い、失敗しても既存ファイルは壊れない。

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use kss_container_api::{AUDIO_EDITOR, DAW_EDITOR, ProfileId, RETRO_EDITOR, SCORE_EDITOR};
use kss_core::hash::base64_encode;

use crate::{Result, ShellState};

/// プロジェクト封筒の形式名。
pub const PROJECT_FORMAT: &str = "kss-project";
/// プロジェクト封筒の版。
pub const PROJECT_VERSION: u64 = 1;
/// プロジェクトファイルの推奨拡張子。
pub const PROJECT_EXTENSION: &str = "kssproj";

/// プロジェクト読込の結果サマリ（表示用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectLoadReport {
    /// 保存時のプロファイル名。
    pub saved_profile: Option<String>,
    /// 読み込んだ音声ドキュメントのタイトル。
    pub document_title: Option<String>,
    /// 読み込んだ DAW ドキュメントのタイトル。
    pub daw_document_title: Option<String>,
    /// 読み込んだ Retro ドキュメントのタイトル。
    pub retro_document_title: Option<String>,
    /// 読み込んだ譜面のタイトル。
    pub score_title: Option<String>,
    /// 読み込んだメディア件数（音声＋DAW/Retro ドキュメント分）。
    pub media_count: usize,
}

impl ProjectLoadReport {
    /// ダイアログ表示用の要約文字列。
    pub fn summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(t) = &self.document_title {
            parts.push(format!("音声「{t}」"));
        }
        if let Some(t) = &self.daw_document_title {
            parts.push(format!("DAW「{t}」"));
        }
        if let Some(t) = &self.retro_document_title {
            parts.push(format!("Retro「{t}」"));
        }
        if let Some(t) = &self.score_title {
            parts.push(format!("譜面「{t}」"));
        }
        parts.push(format!("メディア {} 件", self.media_count));
        format!("プロジェクトを開きました: {}", parts.join(" / "))
    }
}

fn slot_document(value: &Value, key: &str) -> Result<Option<kss_core::Document>> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => kss_core::project::document_from_json(v)
            .map(Some)
            .map_err(|e| format!("プロジェクト内の {key} を検証できませんでした: {e}")),
    }
}

fn slot_score(value: &Value) -> Result<Option<kss_score_model::Score>> {
    match value.get("score") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => kss_score_model::project::score_from_json(v)
            .map(Some)
            .map_err(|e| format!("プロジェクト内の score を検証できませんでした: {e}")),
    }
}

/// 外部メディア参照（`data_base64` 欠落）をプロジェクト基準ディレクトリから解決する。
fn resolve_media_refs(value: &mut Value, slot: &str, base_dir: Option<&Path>) -> Result<()> {
    let Some(doc) = value.get_mut(slot) else {
        return Ok(());
    };
    if doc.is_null() {
        return Ok(());
    }
    let Some(media) = doc.get_mut("media").and_then(|m| m.as_array_mut()) else {
        return Err(format!(
            "プロジェクト内の {slot}.media が配列ではありません"
        ));
    };
    for entry in media.iter_mut() {
        let embedded = entry.get("data_base64").is_some_and(|d| d.is_string());
        if embedded {
            continue;
        }
        let id_hex = entry
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("<unknown>")
            .to_string();
        let source = entry
            .get("source_path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                format!(
                    "メディア {id_hex} のデータがプロジェクトになく、参照先パスもありません（現在の編集は保持されています）"
                )
            })?;
        let candidate: PathBuf = if Path::new(source).is_absolute() {
            PathBuf::from(source)
        } else {
            match base_dir {
                Some(base) => base.join(source),
                None => {
                    return Err(format!(
                        "メディア {id_hex} の参照先 {source} を解決する基準ディレクトリがありません（現在の編集は保持されています）"
                    ));
                }
            }
        };
        let bytes = std::fs::read(&candidate).map_err(|e| {
            format!(
                "メディア {id_hex} を参照先 {} から読み取れません: {e}（現在の編集は保持されています）",
                candidate.display()
            )
        })?;
        entry["data_base64"] = json!(base64_encode(&bytes));
    }
    Ok(())
}

/// 保存時にメディアの `source_path` をプロジェクトディレクトリ基準の相対パスへ寄せる。
fn relativize_media_paths(value: &mut Value, base_dir: &Path) {
    let bases: Vec<PathBuf> = {
        let mut v = vec![base_dir.to_path_buf()];
        if let Ok(canon) = std::fs::canonicalize(base_dir) {
            v.push(canon);
        }
        v
    };
    for slot in ["document", "daw_document", "retro_document"] {
        let Some(media) = value
            .get_mut(slot)
            .and_then(|d| d.get_mut("media"))
            .and_then(|m| m.as_array_mut())
        else {
            continue;
        };
        for entry in media.iter_mut() {
            let Some(src) = entry.get("source_path").and_then(|v| v.as_str()) else {
                continue;
            };
            let src_path = Path::new(src);
            for base in &bases {
                if let Ok(rel) = src_path.strip_prefix(base) {
                    entry["source_path"] = json!(rel.to_string_lossy().into_owned());
                    break;
                }
            }
        }
    }
}

/// 現在のシェル状態をプロジェクト JSON 値へ変換する。
pub fn project_value(state: &ShellState) -> Value {
    json!({
        "format": PROJECT_FORMAT,
        "version": PROJECT_VERSION,
        "application": kss_core::APP_NAME,
        "saved_profile": state.profile().map(|p| p.as_str()),
        "document": state.audio_state().map(|a| kss_core::project::document_to_json(a.document())),
        "daw_document": state.daw_state().map(|d| kss_core::project::document_to_json(d.document())),
        "retro_document": state.retro_state().map(|r| kss_core::project::document_to_json(r.document())),
        "score": state.score_state().map(|s| kss_score_model::project::score_to_json(s.score())),
    })
}

/// 現在のシェル状態をプロジェクト JSON 文字列へ変換する。
pub fn project_to_json_string(state: &ShellState) -> Result<String> {
    serde_json::to_string_pretty(&project_value(state))
        .map_err(|e| format!("プロジェクトを文字列化できません: {e}"))
}

impl ShellState {
    /// WAV ファイルを開く（ダイアログで選んだ実ファイル用）。
    /// 失敗時は現在の編集を変更しない。
    pub fn open_wav_file(&mut self, path: &Path) -> Result<String> {
        let state = self
            .audio_state_mut()
            .ok_or_else(|| "音声編集コンテナが初期化されていません".to_string())?;
        state.load_wav_file(path)?;
        self.sync_from_audio();
        self.refresh_output_source_forced();
        Ok(format!("WAVを開きました: {}", path.display()))
    }

    /// 選択中リージョン（トリム・フェード適用済み）を WAV ファイルへ書き出す。
    pub fn export_wav_file(&mut self, path: &Path) -> Result<String> {
        let state = self
            .audio_state_mut()
            .ok_or_else(|| "音声編集コンテナが初期化されていません".to_string())?;
        state.export_wav_file(path)?;
        Ok(format!("WAVを書き出しました: {}", path.display()))
    }

    /// プロジェクトをファイルへ保存する（原子的書き込み。失敗時は既存ファイルを壊さない）。
    pub fn save_project_file(&self, path: &Path) -> Result<()> {
        let mut value = project_value(self);
        if let Some(dir) = path.parent()
            && !dir.as_os_str().is_empty()
        {
            relativize_media_paths(&mut value, dir);
        }
        let text = serde_json::to_string_pretty(&value)
            .map_err(|e| format!("プロジェクトを文字列化できません: {e}"))?;
        kss_core::fileio::atomic_write(path, text.as_bytes())
            .map_err(|e| format!("{} へ保存できません: {e}", path.display()))
    }

    /// プロジェクトファイルを読み込む。全検証を通るまで現在の編集を変更しない。
    pub fn load_project_file(&mut self, path: &Path) -> Result<ProjectLoadReport> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("{} を読み取れません: {e}", path.display()))?;
        let base_dir = path.parent().map(Path::to_path_buf);
        self.load_project_str(&text, base_dir.as_deref())
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    /// プロジェクト JSON 文字列を読み込む（`base_dir` は外部メディア解決の基準）。
    pub fn load_project_str(
        &mut self,
        text: &str,
        base_dir: Option<&Path>,
    ) -> Result<ProjectLoadReport> {
        let mut value: Value = serde_json::from_str(text).map_err(|e| {
            format!("プロジェクト JSON を読み取れません（現在の編集は保持されています）: {e}")
        })?;
        let format = value
            .get("format")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                "プロジェクトの形式名がありません（現在の編集は保持されています）".to_string()
            })?;
        if format != PROJECT_FORMAT {
            return Err(format!(
                "プロジェクト形式 {format:?} には対応していません（現在の編集は保持されています）"
            ));
        }
        let version = value
            .get("version")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| {
                "プロジェクトの版がありません（現在の編集は保持されています）".to_string()
            })?;
        if version != PROJECT_VERSION {
            return Err(format!(
                "プロジェクト版 {version} には対応していません（対応版: {PROJECT_VERSION}、現在の編集は保持されています）"
            ));
        }
        let saved_profile = value
            .get("saved_profile")
            .and_then(|v| v.as_str())
            .map(str::to_string);

        for slot in ["document", "daw_document", "retro_document"] {
            resolve_media_refs(&mut value, slot, base_dir)?;
        }

        // 参照整合性・ハッシュ検証をすべて通してから差し替える。
        let document = slot_document(&value, "document")?;
        let daw_document = slot_document(&value, "daw_document")?;
        let retro_document = slot_document(&value, "retro_document")?;
        let score = slot_score(&value)?;
        if document.is_none()
            && daw_document.is_none()
            && retro_document.is_none()
            && score.is_none()
        {
            return Err(
                "空のプロジェクト（document / daw_document / retro_document / score がすべて無い）です（現在の編集は保持されています）"
                    .into(),
            );
        }
        let needs_retro_profile = retro_document.is_some();
        let needs_daw_profile =
            daw_document.is_some() || (document.is_some() && !needs_retro_profile);
        let needs_score_profile = score.is_some();
        if (document.is_some() || daw_document.is_some() || needs_retro_profile)
            && needs_score_profile
        {
            return Err(
                "このプロジェクトには音声/DAW/Retro ドキュメントと譜面の両方が含まれており、現在のプロファイル構成では同時に開けません（現在の編集は保持されています）"
                    .into(),
            );
        }
        if daw_document.is_some() && needs_retro_profile {
            return Err(
                "このプロジェクトには DAW と Retro の両方のドキュメントが含まれており、現在のプロファイル構成では同時に開けません（現在の編集は保持されています）"
                    .into(),
            );
        }

        let media_count = document
            .as_ref()
            .map(|d| d.media_store().len())
            .unwrap_or(0)
            + daw_document
                .as_ref()
                .map(|d| d.media_store().len())
                .unwrap_or(0)
            + retro_document
                .as_ref()
                .map(|d| d.media_store().len())
                .unwrap_or(0);
        let document_title = document.as_ref().map(|d| d.title().to_string());
        let daw_document_title = daw_document.as_ref().map(|d| d.title().to_string());
        let retro_document_title = retro_document.as_ref().map(|d| d.title().to_string());
        let score_title = score.as_ref().map(|s| s.title().to_string());

        // 必要なコンテナが無いプロファイルでは、検証後に切り替えてから適用する。
        if needs_score_profile && !self.host.is_initialized(SCORE_EDITOR) {
            self.activate_profile(ProfileId::Score)?;
        } else if needs_retro_profile
            && !(self.host.is_initialized(AUDIO_EDITOR) && self.host.is_initialized(RETRO_EDITOR))
        {
            self.activate_profile(ProfileId::Retro)?;
        } else if needs_daw_profile
            && !(self.host.is_initialized(AUDIO_EDITOR) && self.host.is_initialized(DAW_EDITOR))
        {
            self.activate_profile(ProfileId::Daw)?;
        }

        if let Some(doc) = document {
            let state = self
                .audio_state_mut()
                .ok_or_else(|| "音声編集コンテナが初期化されていません".to_string())?;
            state.replace_document(doc)?;
        }
        if let Some(doc) = daw_document {
            let state = self
                .daw_state_mut()
                .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
            state.replace_document(doc)?;
            self.daw_saved_plugin_states = 0;
        }
        if let Some(doc) = retro_document {
            let state = self
                .retro_state_mut()
                .ok_or_else(|| "Retro コンテナが初期化されていません".to_string())?;
            state.replace_document(doc)?;
        }
        if let Some(score) = score {
            let state = self
                .score_state_mut()
                .ok_or_else(|| "譜面コンテナが初期化されていません".to_string())?;
            state.replace_score_document(score);
        }
        self.sync_from_audio();
        self.refresh_output_source_forced();
        Ok(ProjectLoadReport {
            saved_profile,
            document_title,
            daw_document_title,
            retro_document_title,
            score_title,
            media_count,
        })
    }
}
