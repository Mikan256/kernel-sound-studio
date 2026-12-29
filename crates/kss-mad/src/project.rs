//! `daw_settings.mad` の版付き JSON 変換と完全検証。
//!
//! 形式は `{version: 1, slices: [...], pads: [8], pattern: {bpm, selected_step, steps: [16]}}`。
//! 読込時は型・値域・ID 重複・メディア存在・`end <= frame_count`・パッド／ステップ参照の
//! 整合をすべて検証し、1 件でも不正なら状態を構築せずエラーを返す。

use kss_core::{MediaId, MediaStore};
use serde_json::{Value, json};

use crate::error::{MadError, Result};
use crate::model::{
    MAD_GAIN_DB_MAX, MAD_GAIN_DB_MIN, MAD_PADS, MAD_PATTERN_STEPS, MAD_PITCH_MAX, MAD_PITCH_MIN,
    MAD_SLICE_NAME_MAX_CHARS, MAD_STRETCH_MAX, MAD_STRETCH_MIN, MAD_VELOCITY_MAX, MAD_VELOCITY_MIN,
    MadPattern, MadSlice, MadStep, SliceId, validate_slice_id, validate_state,
};
use crate::state::MadState;

/// MAD JSON のスキーマ版。
pub const MAD_SCHEMA_VERSION: u64 = 1;

fn invalid(ctx: &str, msg: impl std::fmt::Display) -> MadError {
    MadError::InvalidInput(format!("{ctx}: {msg}"))
}

type Map<'a> = &'a serde_json::Map<String, Value>;

fn req_obj<'a>(v: &'a Value, ctx: &str) -> Result<Map<'a>> {
    v.as_object()
        .ok_or_else(|| invalid(ctx, "expected JSON object"))
}

fn req<'a>(obj: Map<'a>, key: &str, ctx: &str) -> Result<&'a Value> {
    obj.get(key)
        .ok_or_else(|| invalid(ctx, format!("missing field {key:?}")))
}

fn req_str(v: &Value, ctx: &str) -> Result<String> {
    v.as_str()
        .map(str::to_string)
        .ok_or_else(|| invalid(ctx, "expected string"))
}

fn req_bool(v: &Value, ctx: &str) -> Result<bool> {
    v.as_bool().ok_or_else(|| invalid(ctx, "expected boolean"))
}

fn req_u64(v: &Value, ctx: &str) -> Result<u64> {
    v.as_u64()
        .ok_or_else(|| invalid(ctx, "expected non-negative integer"))
}

fn req_i64(v: &Value, ctx: &str) -> Result<i64> {
    v.as_i64().ok_or_else(|| invalid(ctx, "expected integer"))
}

fn req_f64(v: &Value, ctx: &str) -> Result<f64> {
    let f = v.as_f64().ok_or_else(|| invalid(ctx, "expected number"))?;
    if !f.is_finite() {
        return Err(invalid(ctx, format!("expected finite number, got {f}")));
    }
    Ok(f)
}

fn req_array<'a>(v: &'a Value, ctx: &str) -> Result<&'a Vec<Value>> {
    v.as_array().ok_or_else(|| invalid(ctx, "expected array"))
}

fn range_i8(v: &Value, ctx: &str, min: i8, max: i8) -> Result<i8> {
    let n = req_i64(v, ctx)?;
    if n < min as i64 || n > max as i64 {
        return Err(invalid(
            ctx,
            format!("value {n} out of range {min}..={max}"),
        ));
    }
    Ok(n as i8)
}

fn range_u8(v: &Value, ctx: &str, min: u8, max: u8) -> Result<u8> {
    let n = req_u64(v, ctx)?;
    if n < min as u64 || n > max as u64 {
        return Err(invalid(
            ctx,
            format!("value {n} out of range {min}..={max}"),
        ));
    }
    Ok(n as u8)
}

fn slice_to_json(slice: &MadSlice) -> Value {
    json!({
        "id": slice.id.0,
        "name": slice.name,
        "media_id": slice.media_id.to_hex(),
        "start": slice.start,
        "end": slice.end,
        "pitch": slice.pitch,
        "stretch": slice.stretch,
        "reverse": slice.reverse,
        "gain_db": slice.gain_db as f64,
        "fade_in": slice.fade_in,
        "fade_out": slice.fade_out,
        "normalize": slice.normalize,
    })
}

fn slice_from_json(v: &Value, ctx: &str, media: &MediaStore) -> Result<MadSlice> {
    let obj = req_obj(v, ctx)?;
    let id_str = req_str(req(obj, "id", ctx)?, ctx)?;
    validate_slice_id(&id_str).map_err(|e| invalid(ctx, e))?;
    let name = req_str(req(obj, "name", ctx)?, ctx)?;
    if name.is_empty() || name.chars().count() > MAD_SLICE_NAME_MAX_CHARS {
        return Err(invalid(
            ctx,
            format!("name must be non-empty and at most {MAD_SLICE_NAME_MAX_CHARS} chars"),
        ));
    }
    let media_hex = req_str(req(obj, "media_id", ctx)?, ctx)?;
    if media_hex.len() != 64
        || !media_hex
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(invalid(
            ctx,
            "media_id must be 64 lowercase hexadecimal characters",
        ));
    }
    let media_id = MediaId::parse_hex(&media_hex).map_err(|e| invalid(ctx, e))?;
    if !media.contains(media_id) {
        return Err(MadError::MediaNotFound(media_id));
    }
    let start = req_u64(req(obj, "start", ctx)?, ctx)?;
    let end = req_u64(req(obj, "end", ctx)?, ctx)?;
    if start >= end {
        return Err(invalid(ctx, format!("start {start} must be < end {end}")));
    }
    if let Some(frame_count) = media.get(media_id).and_then(|r| r.frame_count())
        && end > frame_count
    {
        return Err(invalid(
            ctx,
            format!("end {end} exceeds media frame count {frame_count}"),
        ));
    }
    let pitch = range_i8(
        req(obj, "pitch", ctx)?,
        &format!("{ctx}.pitch"),
        MAD_PITCH_MIN,
        MAD_PITCH_MAX,
    )?;
    let stretch = req_f64(req(obj, "stretch", ctx)?, &format!("{ctx}.stretch"))?;
    if !(MAD_STRETCH_MIN..=MAD_STRETCH_MAX).contains(&stretch) {
        return Err(invalid(
            &format!("{ctx}.stretch"),
            format!("must be in {MAD_STRETCH_MIN}..={MAD_STRETCH_MAX}, got {stretch}"),
        ));
    }
    let reverse = req_bool(req(obj, "reverse", ctx)?, &format!("{ctx}.reverse"))?;
    let gain_db = req_f64(req(obj, "gain_db", ctx)?, &format!("{ctx}.gain_db"))?;
    if !(MAD_GAIN_DB_MIN as f64..=MAD_GAIN_DB_MAX as f64).contains(&gain_db) {
        return Err(invalid(
            &format!("{ctx}.gain_db"),
            format!("must be in {MAD_GAIN_DB_MIN}..={MAD_GAIN_DB_MAX}, got {gain_db}"),
        ));
    }
    let fade_in = req_u64(req(obj, "fade_in", ctx)?, &format!("{ctx}.fade_in"))?;
    let fade_out = req_u64(req(obj, "fade_out", ctx)?, &format!("{ctx}.fade_out"))?;
    let normalize = req_bool(req(obj, "normalize", ctx)?, &format!("{ctx}.normalize"))?;
    Ok(MadSlice {
        id: SliceId(id_str),
        name,
        media_id,
        start,
        end,
        pitch,
        stretch,
        reverse,
        gain_db: gain_db as f32,
        fade_in,
        fade_out,
        normalize,
    })
}

fn step_to_json(step: &MadStep) -> Value {
    json!({
        "on": step.on,
        "slice": step.slice.as_ref().map(|s| s.0.clone()),
        "pitch": step.pitch,
        "velocity": step.velocity,
    })
}

fn step_from_json(v: &Value, ctx: &str, slice_ids: &[SliceId]) -> Result<MadStep> {
    let obj = req_obj(v, ctx)?;
    let on = req_bool(req(obj, "on", ctx)?, &format!("{ctx}.on"))?;
    let slice_v = req(obj, "slice", ctx)?;
    let slice = if slice_v.is_null() {
        None
    } else {
        let s = req_str(slice_v, &format!("{ctx}.slice"))?;
        validate_slice_id(&s).map_err(|e| invalid(ctx, e))?;
        let id = SliceId(s);
        if !slice_ids.contains(&id) {
            return Err(invalid(
                &format!("{ctx}.slice"),
                format!("references unknown slice {}", id),
            ));
        }
        Some(id)
    };
    if on && slice.is_none() {
        return Err(invalid(ctx, "on=true requires a non-null slice"));
    }
    let pitch = range_i8(
        req(obj, "pitch", ctx)?,
        &format!("{ctx}.pitch"),
        MAD_PITCH_MIN,
        MAD_PITCH_MAX,
    )?;
    let velocity = range_u8(
        req(obj, "velocity", ctx)?,
        &format!("{ctx}.velocity"),
        MAD_VELOCITY_MIN,
        MAD_VELOCITY_MAX,
    )?;
    Ok(MadStep {
        on,
        slice,
        pitch,
        velocity,
    })
}

/// MAD 状態を `daw_settings.mad` の JSON 値へ変換する。
pub fn mad_to_json(state: &MadState) -> Value {
    json!({
        "version": MAD_SCHEMA_VERSION,
        "slices": state.slices.iter().map(slice_to_json).collect::<Vec<_>>(),
        "pads": state
            .pads
            .iter()
            .map(|p| p.as_ref().map(|s| Value::String(s.0.clone())).unwrap_or(Value::Null))
            .collect::<Vec<_>>(),
        "pattern": {
            "bpm": state.pattern.bpm,
            "selected_step": state.pattern.selected_step,
            "steps": state.pattern.steps.iter().map(step_to_json).collect::<Vec<_>>(),
        },
    })
}

/// `daw_settings.mad` の JSON 値から MAD 状態を構築する。
///
/// `null` は空の既定状態として扱う。1 件でも不正ならエラーを返す。
pub fn mad_from_json(value: &Value, media: &MediaStore) -> Result<MadState> {
    if value.is_null() {
        return Ok(MadState::default());
    }
    let ctx = "mad";
    let obj = req_obj(value, ctx)?;
    let version = req_u64(req(obj, "version", ctx)?, &format!("{ctx}.version"))?;
    if version != MAD_SCHEMA_VERSION {
        return Err(invalid(
            &format!("{ctx}.version"),
            format!("unsupported version {version} (expected {MAD_SCHEMA_VERSION})"),
        ));
    }

    let mut slices = Vec::new();
    for (index, sv) in req_array(req(obj, "slices", ctx)?, &format!("{ctx}.slices"))?
        .iter()
        .enumerate()
    {
        let sctx = format!("{ctx}.slices[{index}]");
        let slice = slice_from_json(sv, &sctx, media)?;
        if slices.iter().any(|s: &MadSlice| s.id == slice.id) {
            return Err(MadError::DuplicateId(slice.id.to_string()));
        }
        slices.push(slice);
    }

    let pads_v = req_array(req(obj, "pads", ctx)?, &format!("{ctx}.pads"))?;
    if pads_v.len() != MAD_PADS {
        return Err(invalid(
            &format!("{ctx}.pads"),
            format!(
                "must have exactly {MAD_PADS} elements, got {}",
                pads_v.len()
            ),
        ));
    }
    let mut pads: [Option<SliceId>; MAD_PADS] = std::array::from_fn(|_| None);
    for (index, pv) in pads_v.iter().enumerate() {
        let pctx = format!("{ctx}.pads[{index}]");
        if pv.is_null() {
            continue;
        }
        let s = req_str(pv, &pctx)?;
        validate_slice_id(&s).map_err(|e| invalid(&pctx, e))?;
        let id = SliceId(s);
        if !slices.iter().any(|slice| slice.id == id) {
            return Err(invalid(&pctx, format!("references unknown slice {id}")));
        }
        pads[index] = Some(id);
    }

    let pattern_obj = req_obj(req(obj, "pattern", ctx)?, &format!("{ctx}.pattern"))?;
    let bpm = req_f64(
        req(pattern_obj, "bpm", &format!("{ctx}.pattern"))?,
        &format!("{ctx}.pattern.bpm"),
    )?;
    if !bpm.is_finite() || !(crate::model::MAD_BPM_MIN..=crate::model::MAD_BPM_MAX).contains(&bpm) {
        return Err(invalid(
            &format!("{ctx}.pattern.bpm"),
            format!(
                "must be finite and in {}..={}, got {bpm}",
                crate::model::MAD_BPM_MIN,
                crate::model::MAD_BPM_MAX
            ),
        ));
    }
    let selected_step = match pattern_obj.get("selected_step") {
        None => 0,
        Some(v) => {
            let step = req_u64(v, &format!("{ctx}.pattern.selected_step"))?;
            if step >= MAD_PATTERN_STEPS as u64 {
                return Err(invalid(
                    &format!("{ctx}.pattern.selected_step"),
                    format!("must be in 0..={}, got {step}", MAD_PATTERN_STEPS - 1),
                ));
            }
            step as usize
        }
    };
    let steps_v = req_array(
        req(pattern_obj, "steps", &format!("{ctx}.pattern"))?,
        &format!("{ctx}.pattern.steps"),
    )?;
    if steps_v.len() != MAD_PATTERN_STEPS {
        return Err(invalid(
            &format!("{ctx}.pattern.steps"),
            format!(
                "must have exactly {MAD_PATTERN_STEPS} elements, got {}",
                steps_v.len()
            ),
        ));
    }
    let slice_ids: Vec<SliceId> = slices.iter().map(|s| s.id.clone()).collect();
    let mut steps = Vec::with_capacity(MAD_PATTERN_STEPS);
    for (index, sv) in steps_v.iter().enumerate() {
        let sctx = format!("{ctx}.pattern.steps[{index}]");
        steps.push(step_from_json(sv, &sctx, &slice_ids)?);
    }
    let steps: [MadStep; MAD_PATTERN_STEPS] = steps
        .try_into()
        .map_err(|_| invalid(&format!("{ctx}.pattern.steps"), "wrong length"))?;

    let state = MadState::from_parts(
        slices,
        pads,
        MadPattern {
            bpm,
            selected_step,
            steps,
        },
    );
    validate_state(&state, media)?;
    Ok(state)
}

/// JSON 文字列から MAD 状態を構築する。
pub fn mad_from_json_str(s: &str, media: &MediaStore) -> Result<MadState> {
    let value: Value =
        serde_json::from_str(s).map_err(|e| invalid("mad", format!("invalid JSON: {e}")))?;
    mad_from_json(&value, media)
}

/// MAD 状態を JSON 文字列へ変換する。
pub fn mad_to_json_string(state: &MadState) -> Result<String> {
    serde_json::to_string_pretty(&mad_to_json(state))
        .map_err(|e| invalid("mad", format!("failed to serialize JSON: {e}")))
}
