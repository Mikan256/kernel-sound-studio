//! プロジェクトファイル（JSON、版付き）の保存・読込と、実ファイル入出力の窓口。
//!
//! 形式 v2: `{format:"kss-project", version:2, document, daw_document,
//! retro_document, score, daw_settings, retro_settings}`。
//! T37 統合後は DAW/Retro を単一の DAW 状態として `daw_document` /
//! `daw_settings` に保存する（`pattern` も `daw_settings` 内）。旧 v2 の
//! `retro_document` / `retro_settings` は後方互換で読み込み、統合状態へ移行する。
//! 各スロットは `kss-core` / `kss-score-model` の版付き JSON で、無効な
//! スロットは `null`。メディアはハッシュ参照＋埋め込みバイト列で保持する。
//! 統合 `daw_settings`（旧 `retro_settings` は互換読込）には SFZ 音源パス・ビット低減設定・
//! プラグインチェーン状態（ディスクリプタ＋状態バイト列の Base64）を含む。
//! v1（設定スロット無し）も読み込める。その場合は現在の設定を保持する。
//!
//! 読込は「JSON 解析 → 外部メディア解決 → 全ドキュメントの参照整合性・
//! ハッシュ検証 → 設定検証 → プロファイル整合確認」をすべて通った後にだけ
//! 現在の状態を差し替える。途中失敗時は現在の編集を一切変更しない
//! （データ消失の防止）。保存は原子的書き込みで行い、失敗しても既存
//! ファイルは壊れない。
//!
//! 自動保存は編集検知から一定間隔後に自動保存ファイルへ原子的書き込みし、
//! 起動時に復旧できる。未保存の編集がある間は終了時確認の対象になる。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use kss_container_api::{AUDIO_EDITOR, DAW_EDITOR, ProfileId, SCORE_EDITOR};
use kss_container_daw::{
    BitReductionParams, DawState, MadState, PATTERN_STEPS, PatternStep, PluginDescriptor,
    PluginFormat, PluginStateRecord, StepPattern,
};
use kss_core::TickPos;
use kss_core::hash::{base64_decode, base64_encode, sha256};

use crate::{Result, ShellState};

/// プロジェクト封筒の形式名。
pub const PROJECT_FORMAT: &str = "kss-project";
/// プロジェクト封筒の現行版（保存はこの版で行う）。
pub const PROJECT_VERSION: u64 = 2;
/// 読込に対応する最古の版（v1 は設定スロット無しとして互換読込する）。
pub const PROJECT_MIN_VERSION: u64 = 1;
/// プロジェクトファイルの推奨拡張子。
pub const PROJECT_EXTENSION: &str = "kssproj";
/// 自動保存の既定間隔（編集検知からの猶予）。
pub const DEFAULT_AUTOSAVE_INTERVAL: Duration = Duration::from_secs(30);
/// 自動保存パスを上書きする環境変数。
pub const AUTOSAVE_PATH_ENV: &str = "KSS_AUTOSAVE_PATH";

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
    /// プロジェクト封筒の版（v1 / v2）。
    pub version: u64,
    /// 読込時に発生した警告（見つからない SFZ パス等。読込自体は成功）。
    pub warnings: Vec<String>,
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
        parts.push(format!("v{}", self.version));
        if !self.warnings.is_empty() {
            parts.push(format!("警告 {} 件", self.warnings.len()));
        }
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
    // SFZ パスもプロジェクト基準の相対パスへ寄せる（プロジェクトを移動しても開ける）。
    for slot in ["daw_settings", "retro_settings"] {
        let Some(sfz) = value
            .get_mut(slot)
            .and_then(|s| s.get_mut("sfz_path"))
            .and_then(|v| v.as_str().map(str::to_string))
        else {
            continue;
        };
        let sfz_path = Path::new(&sfz);
        for base in &bases {
            if let Ok(rel) = sfz_path.strip_prefix(base) {
                value[slot]["sfz_path"] = json!(rel.to_string_lossy().into_owned());
                break;
            }
        }
    }
}

/// DAW/Retro 設定の検証済み表現（読込時に構築し、適用前にすべて検証する）。
#[derive(Debug, Clone)]
struct ContainerSettings {
    sfz_path: Option<PathBuf>,
    bit_reduction: Option<BitReductionParams>,
    plugins: Vec<PluginStateRecord>,
    /// 統合パターン（`daw_settings.pattern` または旧 `retro_settings.pattern`）。
    pattern: Option<StepPattern>,
    /// パターン編集で選択していたステップ（任意・後方互換）。
    pattern_selected_step: Option<usize>,
    /// 音MAD 状態（`daw_settings.mad`。v2 で欠落/null なら空の既定状態）。
    mad: Option<MadState>,
}

fn bit_reduction_value(params: Option<BitReductionParams>) -> Value {
    match params {
        Some(p) => json!({
            "bit_depth": p.bit_depth,
            "target_sample_rate": p.target_sample_rate,
        }),
        None => Value::Null,
    }
}

fn daw_settings_value(state: &DawState) -> Value {
    json!({
        "sfz_path": state.sfz_path().map(|p| p.to_string_lossy().into_owned()),
        "pattern": pattern_value(state.pattern(), state.pattern_selected_step()),
        "bit_reduction": bit_reduction_value(state.bit_reduction()),
        "mad": state.mad_to_json(),
        "plugins": state.plugin_state_records_cached().iter().map(|r| json!({
            "id": r.descriptor.id,
            "name": r.descriptor.name,
            "format": r.descriptor.format.as_str(),
            "latency_samples": r.latency_samples,
            "state_base64": base64_encode(&r.state),
        })).collect::<Vec<_>>(),
    })
}

/// Retro パターンの JSON 表現（検証は [`parse_pattern_value`]）。
fn pattern_value(pattern: &StepPattern, selected_step: usize) -> Value {
    json!({
        "bpm": pattern.bpm(),
        "selected_step": selected_step,
        "steps": pattern.steps().iter().map(|s| json!({
            "on": s.on,
            "note": s.note,
            "velocity": s.velocity,
        })).collect::<Vec<_>>(),
    })
}

/// `retro_settings.pattern` を検証して取り出す（欠落時は `None`）。
fn parse_pattern_value(
    obj: &serde_json::Map<String, Value>,
    ctx: &str,
) -> Result<Option<StepPattern>> {
    let Some(raw) = obj.get("pattern") else {
        return Ok(None);
    };
    if raw.is_null() {
        return Ok(None);
    }
    let pctx = format!("{ctx}.pattern");
    let po = raw.as_object().ok_or_else(|| {
        format!("{pctx} がオブジェクトではありません（現在の編集は保持されています）")
    })?;
    let bpm = po.get("bpm").and_then(|v| v.as_f64()).ok_or_else(|| {
        format!("{pctx}.bpm が数値ではありません（現在の編集は保持されています）")
    })?;
    let arr = po.get("steps").and_then(|v| v.as_array()).ok_or_else(|| {
        format!("{pctx}.steps が配列ではありません（現在の編集は保持されています）")
    })?;
    if arr.len() != PATTERN_STEPS {
        return Err(format!(
            "{pctx}.steps は {PATTERN_STEPS} 件である必要があります（現在の編集は保持されています）"
        ));
    }
    let mut steps = [PatternStep::default(); PATTERN_STEPS];
    for (i, entry) in arr.iter().enumerate() {
        let eo = entry.as_object().ok_or_else(|| {
            format!(
                "{pctx}.steps[{i}] がオブジェクトではありません（現在の編集は保持されています）"
            )
        })?;
        let on = eo.get("on").and_then(|v| v.as_bool()).ok_or_else(|| {
            format!("{pctx}.steps[{i}].on が真偽値ではありません（現在の編集は保持されています）")
        })?;
        let get_u8 = |name: &str| -> Result<u8> {
            let v = eo
                .get(name)
                .and_then(|x| x.as_u64())
                .ok_or_else(|| format!("{pctx}.steps[{i}].{name} が非負の整数ではありません（現在の編集は保持されています）"))?;
            u8::try_from(v).map_err(|_| {
                format!("{pctx}.steps[{i}].{name} が範囲外です（現在の編集は保持されています）")
            })
        };
        let note = get_u8("note")?;
        let velocity = get_u8("velocity")?;
        if note > 127 {
            return Err(format!(
                "{pctx}.steps[{i}].note が範囲外です（現在の編集は保持されています）"
            ));
        }
        if velocity == 0 || velocity > 127 {
            return Err(format!(
                "{pctx}.steps[{i}].velocity が範囲外です（現在の編集は保持されています）"
            ));
        }
        steps[i] = PatternStep { on, note, velocity };
    }
    let mut pattern = StepPattern::new();
    pattern.restore(steps, bpm);
    Ok(Some(pattern))
}

fn merge_container_settings(
    daw: Option<ContainerSettings>,
    retro: Option<ContainerSettings>,
    warnings: &mut Vec<String>,
) -> Option<ContainerSettings> {
    match (daw, retro) {
        (None, None) => None,
        (Some(s), None) | (None, Some(s)) => Some(s),
        (Some(d), Some(r)) => {
            if d.sfz_path.is_some() && r.sfz_path.is_some() && d.sfz_path != r.sfz_path {
                warnings.push(
                    "daw_settings と retro_settings の SFZ パスが異なるため daw_settings を優先しました"
                        .into(),
                );
            }
            let bit_reduction = if d.bit_reduction.is_some() {
                if r.bit_reduction.is_some() && d.bit_reduction != r.bit_reduction {
                    warnings.push(
                        "daw_settings と retro_settings のビット低減設定が異なるため daw_settings を優先しました"
                            .into(),
                    );
                }
                d.bit_reduction
            } else {
                r.bit_reduction
            };
            let d_pattern_active = d
                .pattern
                .as_ref()
                .is_some_and(|p| p.steps().iter().any(|s| s.on));
            let r_pattern_active = r
                .pattern
                .as_ref()
                .is_some_and(|p| p.steps().iter().any(|s| s.on));
            let pattern = match (d.pattern, r.pattern) {
                (Some(dp), Some(rp)) => {
                    if r_pattern_active && !d_pattern_active {
                        Some(rp)
                    } else {
                        if d_pattern_active && r_pattern_active && dp != rp {
                            warnings.push(
                                "daw_settings と retro_settings のパターンが異なるため daw_settings を優先しました"
                                    .into(),
                            );
                        }
                        Some(dp)
                    }
                }
                (Some(dp), None) => Some(dp),
                (None, Some(rp)) => Some(rp),
                (None, None) => None,
            };
            let plugins = if d.plugins.is_empty() {
                r.plugins
            } else {
                d.plugins
            };
            let mad = match (d.mad, r.mad) {
                (Some(dm), Some(rm)) => {
                    if dm != rm {
                        warnings.push(
                            "daw_settings と retro_settings の音MAD 状態が異なるため daw_settings を優先しました"
                                .into(),
                        );
                    }
                    Some(dm)
                }
                (Some(dm), None) => Some(dm),
                (None, Some(rm)) => Some(rm),
                (None, None) => None,
            };
            Some(ContainerSettings {
                sfz_path: d.sfz_path.or(r.sfz_path),
                bit_reduction,
                plugins,
                pattern,
                pattern_selected_step: d.pattern_selected_step.or(r.pattern_selected_step),
                mad,
            })
        }
    }
}

fn plugin_format_from_str(s: &str, ctx: &str) -> Result<PluginFormat> {
    match s {
        "clap" => Ok(PluginFormat::Clap),
        "vst3" => Ok(PluginFormat::Vst3),
        other => Err(format!(
            "プロジェクト内の {ctx} のプラグイン形式 {other:?} に対応していません（現在の編集は保持されています）"
        )),
    }
}

/// v2 の設定スロットを検証して取り出す。スロットが無い/null なら `None`。
/// `doc_sample_rate` は対応ドキュメントのサンプルレート（ビット低減の範囲検証用）。
fn parse_container_settings(
    value: &Value,
    key: &str,
    doc_sample_rate: u32,
    base_dir: Option<&Path>,
    daw_media: Option<&kss_core::MediaStore>,
) -> Result<Option<ContainerSettings>> {
    let Some(raw) = value.get(key) else {
        return Ok(None);
    };
    if raw.is_null() {
        return Ok(None);
    }
    let ctx = format!("プロジェクト内の {key}");
    let obj = raw.as_object().ok_or_else(|| {
        format!("{ctx} がオブジェクトではありません（現在の編集は保持されています）")
    })?;
    let req = |name: &str| -> Result<&Value> {
        obj.get(name)
            .ok_or_else(|| format!("{ctx} に {name} がありません（現在の編集は保持されています）"))
    };
    // SFZ パス（相対ならプロジェクト基準で解決し、存在すれば正規化する）。
    let sfz_raw = req("sfz_path")?;
    let sfz_path = if sfz_raw.is_null() {
        None
    } else {
        let s = sfz_raw.as_str().ok_or_else(|| {
            format!("{ctx}.sfz_path が文字列ではありません（現在の編集は保持されています）")
        })?;
        if s.is_empty() {
            return Err(format!(
                "{ctx}.sfz_path が空です（現在の編集は保持されています）"
            ));
        }
        let candidate = if Path::new(s).is_absolute() {
            PathBuf::from(s)
        } else {
            match base_dir {
                Some(base) => base.join(s),
                None => PathBuf::from(s),
            }
        };
        Some(std::fs::canonicalize(&candidate).unwrap_or_else(|_| candidate.clone()))
    };
    // ビット低減（範囲は対応ドキュメントのサンプルレートで検証する）。
    let bit_raw = req("bit_reduction")?;
    let bit_reduction = if bit_raw.is_null() {
        None
    } else {
        let bo = bit_raw.as_object().ok_or_else(|| {
            format!(
                "{ctx}.bit_reduction がオブジェクトではありません（現在の編集は保持されています）"
            )
        })?;
        let get_u64 = |name: &str| -> Result<u64> {
            bo.get(name)
                .and_then(|v| v.as_u64())
                .ok_or_else(|| {
                    format!("{ctx}.bit_reduction.{name} が非負の整数ではありません（現在の編集は保持されています）")
                })
        };
        let bit_depth = u8::try_from(get_u64("bit_depth")?).map_err(|_| {
            format!("{ctx}.bit_reduction.bit_depth が範囲外です（現在の編集は保持されています）")
        })?;
        let target_sample_rate = u32::try_from(get_u64("target_sample_rate")?).map_err(|_| {
            format!("{ctx}.bit_reduction.target_sample_rate が範囲外です（現在の編集は保持されています）")
        })?;
        let params = BitReductionParams {
            bit_depth,
            target_sample_rate,
        };
        params.validate(doc_sample_rate).map_err(|e| {
            format!("{ctx}.bit_reduction が無効です: {e}（現在の編集は保持されています）")
        })?;
        Some(params)
    };
    // プラグインチェーン（ディスクリプタ＋状態バイト列）。
    let plugins_raw = req("plugins")?;
    let plugins_arr = plugins_raw.as_array().ok_or_else(|| {
        format!("{ctx}.plugins が配列ではありません（現在の編集は保持されています）")
    })?;
    let mut plugins = Vec::with_capacity(plugins_arr.len());
    for (i, entry) in plugins_arr.iter().enumerate() {
        let pctx = format!("{ctx}.plugins[{i}]");
        let po = entry.as_object().ok_or_else(|| {
            format!("{pctx} がオブジェクトではありません（現在の編集は保持されています）")
        })?;
        let pget = |name: &str| -> Result<&Value> {
            po.get(name).ok_or_else(|| {
                format!("{pctx} に {name} がありません（現在の編集は保持されています）")
            })
        };
        let id = pget("id")?.as_str().map(str::to_string).ok_or_else(|| {
            format!("{pctx}.id が文字列ではありません（現在の編集は保持されています）")
        })?;
        if id.is_empty() {
            return Err(format!(
                "{pctx}.id が空です（現在の編集は保持されています）"
            ));
        }
        let name = pget("name")?.as_str().map(str::to_string).ok_or_else(|| {
            format!("{pctx}.name が文字列ではありません（現在の編集は保持されています）")
        })?;
        let format_str = pget("format")?.as_str().ok_or_else(|| {
            format!("{pctx}.format が文字列ではありません（現在の編集は保持されています）")
        })?;
        let format = plugin_format_from_str(format_str, &pctx)?;
        let latency_samples = u32::try_from(
            pget("latency_samples")?
                .as_u64()
                .ok_or_else(|| format!("{pctx}.latency_samples が非負の整数ではありません（現在の編集は保持されています）"))?,
        )
        .map_err(|_| format!("{pctx}.latency_samples が範囲外です（現在の編集は保持されています）"))?;
        let state_b64 = pget("state_base64")?.as_str().ok_or_else(|| {
            format!("{pctx}.state_base64 が文字列ではありません（現在の編集は保持されています）")
        })?;
        let state = base64_decode(state_b64).map_err(|e| {
            format!("{pctx}.state_base64 を復号できません: {e}（現在の編集は保持されています）")
        })?;
        plugins.push(PluginStateRecord {
            descriptor: PluginDescriptor::new(id, name, format, latency_samples),
            state,
            latency_samples,
        });
    }
    // パターン（T37: DAW/Retro 統合設定のどちらにも任意で含まれる）。
    let pattern = parse_pattern_value(obj, &ctx)?;
    let pattern_selected_step = match obj.get("pattern").and_then(|p| p.get("selected_step")) {
        None | Some(Value::Null) => None,
        Some(v) => {
            let n = v.as_u64().ok_or_else(|| {
                format!("{ctx}.pattern.selected_step が数値ではありません（現在の編集は保持されています）")
            })? as usize;
            if n >= PATTERN_STEPS {
                return Err(format!(
                    "{ctx}.pattern.selected_step は 0..{PATTERN_STEPS} である必要があります（現在の編集は保持されています）"
                ));
            }
            Some(n)
        }
    };
    // 音MAD（`daw_settings.mad`。任意・v1 には無い。欠落/null は空の既定状態）。
    let mad = match obj.get("mad") {
        None | Some(Value::Null) => Some(MadState::default()),
        Some(raw_mad) => {
            let media = daw_media.ok_or_else(|| {
                format!(
                    "{ctx}.mad を検証する対応 DAW ドキュメントがありません（現在の編集は保持されています）"
                )
            })?;
            let state = kss_container_daw::mad::mad_from_json(raw_mad, media).map_err(|e| {
                format!("{ctx}.mad を検証できませんでした: {e}（現在の編集は保持されています）")
            })?;
            Some(state)
        }
    };
    Ok(Some(ContainerSettings {
        sfz_path,
        bit_reduction,
        plugins,
        pattern,
        pattern_selected_step,
        mad,
    }))
}

/// 現在のシェル状態をプロジェクト JSON 値へ変換する（v2）。
pub fn project_value(state: &ShellState) -> Value {
    json!({
        "format": PROJECT_FORMAT,
        "version": PROJECT_VERSION,
        "application": kss_core::APP_NAME,
        "saved_profile": state.profile().map(|p| p.as_str()),
        "document": state.audio_state().map(|a| kss_core::project::document_to_json(a.document())),
        // T37: DAW/Retro は単一状態。保存は daw_document / daw_settings に統合する。
        "daw_document": state.daw_state().map(|d| kss_core::project::document_to_json(d.document())),
        "retro_document": Value::Null,
        "score": state.score_state().map(|s| kss_score_model::project::score_to_json(s.score())),
        "daw_settings": state.daw_state().map(daw_settings_value),
        "retro_settings": Value::Null,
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

    /// WAV ファイルを DAW マルチトラック・タイムラインへ追加する（新しいトラック、再生位置へ配置）。
    pub fn open_daw_wav_file(&mut self, path: &Path) -> Result<String> {
        let playhead = self.host().transport().position;
        let state = self
            .daw_state_mut()
            .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
        let region_id = state.import_wav_file_new_track(path, playhead)?;
        self.note_edit(std::time::Instant::now());
        self.refresh_output_source_forced();
        Ok(format!(
            "WAVをタイムラインへ追加しました: {} (region {})",
            path.display(),
            region_id.as_u64()
        ))
    }

    /// DAW タイムラインの全トラックをオフラインでミックスし、WAV ファイルへ書き出す。
    pub fn export_daw_mix_file(&mut self, path: &Path) -> Result<String> {
        let state = self
            .daw_state()
            .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
        let buffer = state.export_mix_wav_file(path)?;
        Ok(format!(
            "ミックスWAVを書き出しました: {} ({} frames, {} ch)",
            path.display(),
            buffer.frames(),
            buffer.channels()
        ))
    }

    /// DAW タイムライン編集後に未保存通知と実時間音源を更新する（UI 直接編集用）。
    pub fn notify_daw_edit(&mut self) {
        self.note_edit(std::time::Instant::now());
        self.refresh_output_source_forced();
    }

    /// プロジェクトをファイルへ保存する（原子的書き込み。失敗時は既存ファイルを壊さない）。
    /// 成功すると保存先が現在のプロジェクトとして記録され、未保存状態は解消される。
    pub fn save_project_file(&mut self, path: &Path) -> Result<()> {
        let mut value = project_value(self);
        if let Some(dir) = path.parent()
            && !dir.as_os_str().is_empty()
        {
            relativize_media_paths(&mut value, dir);
        }
        let text = serde_json::to_string_pretty(&value)
            .map_err(|e| format!("プロジェクトを文字列化できません: {e}"))?;
        kss_core::fileio::atomic_write(path, text.as_bytes())
            .map_err(|e| format!("{} へ保存できません: {e}", path.display()))?;
        self.project_path = Some(path.to_path_buf());
        self.saved_fingerprint = Some(self.content_fingerprint());
        self.dirty_since = None;
        self.edit_hint_dirty = false;
        self.exit_confirmation_pending = false;
        self.force_exit = false;
        // 明示保存が済んだ自動保存コピーは復旧用に不要になった。
        let _ = self.discard_autosave();
        Ok(())
    }

    /// プロジェクトファイルを読み込む。全検証を通るまで現在の編集を変更しない。
    pub fn load_project_file(&mut self, path: &Path) -> Result<ProjectLoadReport> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("{} を読み取れません: {e}", path.display()))?;
        let base_dir = path.parent().map(Path::to_path_buf);
        let report = self
            .load_project_inner(&text, base_dir.as_deref(), false)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        self.project_path = Some(path.to_path_buf());
        Ok(report)
    }

    /// プロジェクト JSON 文字列を読み込む（`base_dir` は外部メディア解決の基準）。
    pub fn load_project_str(
        &mut self,
        text: &str,
        base_dir: Option<&Path>,
    ) -> Result<ProjectLoadReport> {
        self.load_project_inner(text, base_dir, false)
    }

    /// 読込の共通処理。`recovered` の場合は自動保存からの復旧として
    /// 「未保存」状態のままにする（明示保存まで保存済みにしない）。
    fn load_project_inner(
        &mut self,
        text: &str,
        base_dir: Option<&Path>,
        recovered: bool,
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
        if !(PROJECT_MIN_VERSION..=PROJECT_VERSION).contains(&version) {
            return Err(format!(
                "プロジェクト版 {version} には対応していません（対応版: {PROJECT_MIN_VERSION} / {PROJECT_VERSION}、現在の編集は保持されています）"
            ));
        }
        let saved_profile = value
            .get("saved_profile")
            .and_then(|v| v.as_str())
            .map(|s| {
                if s == "retro" {
                    "daw".to_string()
                } else {
                    s.to_string()
                }
            });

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
        let needs_score_profile = score.is_some();
        let has_combined_docs = daw_document.is_some() || retro_document.is_some();
        if (document.is_some() || has_combined_docs) && needs_score_profile {
            return Err(
                "このプロジェクトには音声/DAW/Retro ドキュメントと譜面の両方が含まれており、現在のプロファイル構成では同時に開けません（現在の編集は保持されています）"
                    .into(),
            );
        }
        let mut warnings: Vec<String> = Vec::new();
        let retro_document_title = retro_document.as_ref().map(|d| d.title().to_string());

        // T37: 旧 v2 で DAW / Retro 両ドキュメントがある場合は DAW ドキュメントへ
        // 統合し、Retro 側の MIDI ノートを取り込む（単一状態で失わない）。
        let mut merged_retro_notes: Vec<(i64, u64, u8, u8)> = Vec::new();
        let unified_daw_document = match (daw_document, retro_document) {
            (Some(daw_doc), Some(retro_doc)) => {
                let mut existing: std::collections::HashSet<(i64, u64, u8, u8)> = daw_doc
                    .notes()
                    .map(|n| (n.start_tick().0, n.length_ticks(), n.pitch(), n.velocity()))
                    .collect();
                for n in retro_doc.notes() {
                    let key = (n.start_tick().0, n.length_ticks(), n.pitch(), n.velocity());
                    if existing.insert(key) {
                        merged_retro_notes.push(key);
                    }
                }
                warnings.push(format!(
                    "DAW と Retro の両ドキュメントを単一状態へ統合しました（Retro から {} 音符を取り込み）",
                    merged_retro_notes.len()
                ));
                Some(daw_doc)
            }
            (Some(doc), None) | (None, Some(doc)) => Some(doc),
            (None, None) => None,
        };
        let unified_sample_rate = unified_daw_document
            .as_ref()
            .map(|d| d.tempo_map().sample_rate().get())
            .unwrap_or(48_000);
        let needs_daw_profile = unified_daw_document.is_some() || document.is_some();

        // v2 設定（SFZ パス・ビット低減・プラグイン状態・パターン）を適用前に検証する。
        // v1 には設定スロットが無いため `None` になり、現在の設定を保持する。
        let daw_media = unified_daw_document.as_ref().map(|d| d.media_store());
        let daw_settings = parse_container_settings(
            &value,
            "daw_settings",
            unified_sample_rate,
            base_dir,
            daw_media,
        )?;
        let retro_settings = parse_container_settings(
            &value,
            "retro_settings",
            unified_sample_rate,
            base_dir,
            daw_media,
        )?;
        if daw_settings.is_some() && unified_daw_document.is_none() {
            return Err(
                "プロジェクト内の daw_settings には対応する DAW/Retro ドキュメントがありません（現在の編集は保持されています）"
                    .into(),
            );
        }
        if retro_settings.is_some() && unified_daw_document.is_none() {
            return Err(
                "プロジェクト内の retro_settings には対応する DAW/Retro ドキュメントがありません（現在の編集は保持されています）"
                    .into(),
            );
        }
        let merged_settings = merge_container_settings(daw_settings, retro_settings, &mut warnings);
        if let Some(sfz) = merged_settings.as_ref().and_then(|s| s.sfz_path.as_ref())
            && !sfz.is_file()
        {
            warnings.push(format!(
                "DAW/Retro SFZ 音源が見つかりません: {}（パスは保持されています）",
                sfz.display()
            ));
        }

        let media_count = document
            .as_ref()
            .map(|d| d.media_store().len())
            .unwrap_or(0)
            + unified_daw_document
                .as_ref()
                .map(|d| d.media_store().len())
                .unwrap_or(0);
        let document_title = document.as_ref().map(|d| d.title().to_string());
        let daw_document_title = unified_daw_document.as_ref().map(|d| d.title().to_string());
        let score_title = score.as_ref().map(|s| s.title().to_string());

        // 必要なコンテナが無いプロファイルでは、検証後に切り替えてから適用する。
        if needs_score_profile && !self.host.is_initialized(SCORE_EDITOR) {
            self.activate_profile(ProfileId::Score)?;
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
        if let Some(doc) = unified_daw_document {
            let state = self
                .daw_state_mut()
                .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
            // プラグイン復元をドキュメント差し替えより先に行い、失敗時は
            // ドキュメントを差し替えない（チェーン自体も失敗時は保持される）。
            let daw_plugin_count = match &merged_settings {
                Some(settings) => {
                    state.restore_plugin_chain(&settings.plugins)?;
                    settings.plugins.len()
                }
                None => 0,
            };
            state.replace_document(doc)?;
            if let Some(settings) = &merged_settings {
                state.restore_sfz_path(settings.sfz_path.clone());
                state.set_bit_reduction(settings.bit_reduction)?;
                if let Some(pattern) = &settings.pattern {
                    state.restore_pattern(pattern.clone());
                }
                if let Some(step) = settings.pattern_selected_step {
                    state.set_pattern_selected_step(step)?;
                }
                if let Some(mad) = &settings.mad {
                    state.replace_mad_state(mad.clone())?;
                }
            }
            // 統合時に取り込んだ Retro MIDI ノートを追加する。
            for (start_tick, length_ticks, pitch, velocity) in merged_retro_notes {
                state.add_note(
                    TickPos(start_tick),
                    length_ticks.max(1),
                    pitch,
                    velocity.max(1),
                )?;
            }
            self.daw_saved_plugin_states = daw_plugin_count;
        }
        if let Some(score) = score {
            let state = self
                .score_state_mut()
                .ok_or_else(|| "譜面コンテナが初期化されていません".to_string())?;
            state.replace_score_document(score);
        }
        self.sync_from_audio();
        self.refresh_output_source_forced();
        self.exit_confirmation_pending = false;
        self.force_exit = false;
        self.dirty_since = None;
        self.edit_hint_dirty = recovered;
        if recovered {
            // 自動保存からの復旧は「未保存」として扱い、終了時確認の対象にする。
            // 復旧元のプロジェクトパスは自動保存ファイル側で引き継ぐ。
            self.saved_fingerprint = None;
            if let Some(origin) = value
                .get("project_path")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            {
                self.project_path = Some(PathBuf::from(origin));
            }
        } else {
            self.saved_fingerprint = Some(self.content_fingerprint());
            // ファイル経由の読込では呼び出し側が保存先を設定し直す。
            self.project_path = None;
        }
        Ok(ProjectLoadReport {
            saved_profile,
            document_title,
            daw_document_title,
            retro_document_title,
            score_title,
            media_count,
            version,
            warnings,
        })
    }
}

/// 自動保存ファイルの既定パス。
///
/// `KSS_AUTOSAVE_PATH` があればそれを最優先し、次に
/// `$XDG_STATE_HOME/kernel-sound-studio/autosave.kssproj`、
/// `$HOME/.local/state/kernel-sound-studio/autosave.kssproj` の順。
/// どれも決まらなければ `None`（自動保存なし）。
pub fn default_autosave_path() -> Option<PathBuf> {
    if let Some(raw) = std::env::var_os(AUTOSAVE_PATH_ENV)
        && !raw.is_empty()
    {
        return Some(PathBuf::from(raw));
    }
    if let Some(xdg) = std::env::var_os("XDG_STATE_HOME")
        && !xdg.is_empty()
    {
        return Some(
            PathBuf::from(xdg)
                .join("kernel-sound-studio")
                .join("autosave.kssproj"),
        );
    }
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(|home| {
            PathBuf::from(home)
                .join(".local")
                .join("state")
                .join("kernel-sound-studio")
                .join("autosave.kssproj")
        })
}

impl ShellState {
    /// 現在の内容指紋（v2 JSON 全体の SHA-256 16 進）。
    ///
    /// ドキュメント・設定・プラグイン状態のすべてを含むため、コマンド経由でない
    /// 直接編集も含めて未保存判定に使える。
    pub fn content_fingerprint(&self) -> String {
        let text = project_value(self).to_string();
        kss_core::hash::to_hex(&sha256(text.as_bytes()))
    }

    /// 現在のプロジェクトの保存先。
    pub fn project_path(&self) -> Option<&Path> {
        self.project_path.as_deref()
    }

    /// 未保存の変更があるか（自動保存だけの状態も「未保存」として数える）。
    pub fn is_dirty(&self) -> bool {
        match &self.saved_fingerprint {
            Some(saved) => saved != &self.content_fingerprint(),
            None => self.profile().is_some(),
        }
    }

    /// 終了時に未保存確認が必要か。
    pub fn needs_unsaved_confirmation(&self) -> bool {
        self.is_dirty()
    }

    /// 状態表示用のラベル。
    pub fn unsaved_status_label(&self) -> &'static str {
        if self.is_dirty() {
            "未保存の変更あり"
        } else {
            "保存済み"
        }
    }

    /// 編集を検知した時刻を記録し、間隔が来ていれば自動保存する（編集後保存）。
    pub fn note_edit(&mut self, now: Instant) {
        self.edit_hint_dirty = true;
        if self.dirty_since.is_none() {
            self.dirty_since = Some(now);
        }
        let _ = self.autosave_if_due_at(now);
    }

    /// 編集検知ヒントによる未保存表示（権威判定は [`Self::is_dirty`]）。
    pub fn has_unsaved_hint(&self) -> bool {
        self.edit_hint_dirty
    }

    /// 自動保存パスを設定する（`None` で自動保存を止める）。
    pub fn set_autosave_path(&mut self, path: Option<PathBuf>) {
        self.autosave_path = path;
    }

    /// 現在の自動保存パス。
    pub fn autosave_path(&self) -> Option<&Path> {
        self.autosave_path.as_deref()
    }

    /// 自動保存の間隔を設定する（編集検知からの猶予。0 で編集のたびに保存）。
    pub fn set_autosave_interval(&mut self, interval: Duration) {
        self.autosave_interval = interval;
    }

    /// 現在の自動保存間隔。
    pub fn autosave_interval(&self) -> Duration {
        self.autosave_interval
    }

    /// 自動保存を有効化する（パス＋間隔）。
    pub fn enable_autosave(&mut self, path: PathBuf, interval: Duration) {
        self.autosave_path = Some(path);
        self.autosave_interval = interval;
    }

    /// 既定パスで自動保存を有効化する。パスが決まらなければ `None` を返す。
    pub fn enable_default_autosave(&mut self) -> Option<PathBuf> {
        let path = default_autosave_path()?;
        self.autosave_path = Some(path.clone());
        Some(path)
    }

    /// 直近の自動保存時刻。
    pub fn last_autosave_at(&self) -> Option<Instant> {
        self.last_autosave_at
    }

    /// 未保存の編集を検知して自動保存の起算点を作る（UI の定期チェック用）。
    /// 自動保存も試み、保存したかどうかを返す。
    pub fn observe_and_autosave_if_due(&mut self, now: Instant) -> Result<bool> {
        if self.autosave_path.is_none() {
            return Ok(false);
        }
        let dirty = self.is_dirty();
        self.edit_hint_dirty = dirty;
        if dirty && self.dirty_since.is_none() {
            self.dirty_since = Some(now);
        }
        self.autosave_if_due_at(now)
    }

    /// 編集検知から間隔が経過した未保存編集を自動保存ファイルへ書き出す。
    /// 書き出したら `Ok(true)`。
    pub fn autosave_if_due_at(&mut self, now: Instant) -> Result<bool> {
        if self.autosave_path.is_none() {
            return Ok(false);
        }
        let Some(since) = self.dirty_since else {
            return Ok(false);
        };
        if now.duration_since(since) < self.autosave_interval {
            return Ok(false);
        }
        self.write_autosave_at(now)
    }

    /// 現在時刻で自動保存の要否を判定する。
    pub fn autosave_if_due_now(&mut self) -> Result<bool> {
        self.observe_and_autosave_if_due(Instant::now())
    }

    /// 未保存の変更を今すぐ自動保存ファイルへ書き出す。書き出したら `Ok(true)`。
    pub fn autosave_now(&mut self) -> Result<bool> {
        self.write_autosave_at(Instant::now())
    }

    fn write_autosave_at(&mut self, now: Instant) -> Result<bool> {
        let Some(path) = self.autosave_path.clone() else {
            return Ok(false);
        };
        if !self.is_dirty() {
            self.dirty_since = None;
            return Ok(false);
        }
        let mut value = project_value(self);
        // 復旧時に元の保存先を引き継げるよう、現在地を併記する。
        value["project_path"] = match &self.project_path {
            Some(p) => json!(p.to_string_lossy().into_owned()),
            None => Value::Null,
        };
        if let Some(dir) = path.parent()
            && !dir.as_os_str().is_empty()
        {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("自動保存先ディレクトリを作成できません: {e}"))?;
            relativize_media_paths(&mut value, dir);
        }
        let text = serde_json::to_string_pretty(&value)
            .map_err(|e| format!("自動保存内容を文字列化できません: {e}"))?;
        kss_core::fileio::atomic_write(&path, text.as_bytes())
            .map_err(|e| format!("{} へ自動保存できません: {e}", path.display()))?;
        self.last_autosave_at = Some(now);
        // 自動保存はプロジェクトへの明示保存ではないため、未保存状態は維持する。
        self.dirty_since = None;
        Ok(true)
    }

    /// 自動保存ファイルを削除する（ファイルが無ければ成功扱い）。
    pub fn discard_autosave(&mut self) -> Result<()> {
        let Some(path) = self.autosave_path.clone() else {
            return Ok(());
        };
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("自動保存ファイルを削除できません: {e}")),
        }
    }

    /// 起動時復旧: 自動保存ファイルがあれば読み込む。
    ///
    /// 自動保存パスが未設定なら既定パスを使う。ファイルが無ければ `Ok(None)`。
    /// 復旧した内容は未保存として扱われる（終了時確認の対象）。
    pub fn recover_autosave_if_present(&mut self) -> Result<Option<ProjectLoadReport>> {
        let path = match &self.autosave_path {
            Some(p) => p.clone(),
            None => match default_autosave_path() {
                Some(p) => {
                    self.autosave_path = Some(p.clone());
                    p
                }
                None => return Ok(None),
            },
        };
        if !path.is_file() {
            return Ok(None);
        }
        let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("自動保存ファイル {} を読み取れません: {e}", path.display()))?;
        let base_dir = path.parent().map(Path::to_path_buf);
        let report = self.load_project_inner(&text, base_dir.as_deref(), true)?;
        Ok(Some(report))
    }

    /// 終了を試みる。未保存なら確認フラグを立てて `false` を返す（終了しない）。
    pub fn request_exit(&mut self) -> bool {
        if self.force_exit || !self.is_dirty() {
            true
        } else {
            self.exit_confirmation_pending = true;
            false
        }
    }

    /// ウィンドウ終了可否の判定（未保存なら確認表示へ回して終了を止める）。
    pub fn should_allow_window_close(&mut self) -> bool {
        self.request_exit()
    }

    /// 未保存確認を表示中か。
    pub fn exit_confirmation_pending(&self) -> bool {
        self.exit_confirmation_pending
    }

    /// 未保存確認を閉じる（終了を取りやめる）。
    pub fn cancel_exit(&mut self) {
        self.exit_confirmation_pending = false;
    }

    /// 未保存を破棄して終了する（自動保存コピーも削除する）。
    pub fn confirm_exit_discard(&mut self) -> Result<()> {
        self.discard_autosave()?;
        self.force_exit = true;
        self.exit_confirmation_pending = false;
        Ok(())
    }
}
