//! ドキュメントのプロジェクト JSON（版付き）。
//!
//! 形式: `{format:"kss-document", version:1, ...}`。
//! メディアは内容ハッシュ（[`MediaId`] の 16 進）で参照し、原本バイト列は
//! Base64 で埋め込む（`data_base64` を欠く外部参照のみのエントリは、
//! アプリ層がファイルから解決して埋め込んでから渡す。解決できない場合は
//! 黙って読み飛ばさずエラーにする）。
//!
//! 読込時は参照整合性をすべて検証する: ID 重複、クリップ→メディア、
//! リージョン→トラック/クリップ、ノート→MIDI クリップ、レーン→トラック、
//! パラメータ範囲、メディアのハッシュとバイト長、既知のフレーム数に対する
//! リージョン範囲。1 件でも不正ならドキュメントは構築されない。

use serde_json::{Value, json};

use crate::error::{CoreError, Result};
use crate::hash::base64_decode;
use crate::media::MediaId;
use crate::model::{
    AutomationLane, AutomationPoint, AutomationPointId, Clip, ClipId, ClipKind, Document, Marker,
    MarkerId, Note, NoteId, Region, RegionId, Track, TrackId, validate_gain_db, validate_pan,
};
use crate::time::{MicroBpm, SamplePos, SampleRate, TempoEvent, TempoMap, TickPos};

/// ドキュメント JSON の形式名。
pub const DOCUMENT_PROJECT_FORMAT: &str = "kss-document";
/// ドキュメント JSON の版。
pub const DOCUMENT_PROJECT_VERSION: u64 = 1;

fn invalid(ctx: &str, msg: impl std::fmt::Display) -> CoreError {
    CoreError::InvalidInput(format!("{ctx}: {msg}"))
}

fn req<'a>(obj: &'a serde_json::Map<String, Value>, key: &str, ctx: &str) -> Result<&'a Value> {
    obj.get(key)
        .ok_or_else(|| invalid(ctx, format!("missing field {key:?}")))
}

fn req_obj<'a>(v: &'a Value, ctx: &str) -> Result<&'a serde_json::Map<String, Value>> {
    v.as_object()
        .ok_or_else(|| invalid(ctx, "expected JSON object"))
}

fn req_str(v: &Value, ctx: &str) -> Result<String> {
    v.as_str()
        .map(str::to_string)
        .ok_or_else(|| invalid(ctx, "expected string"))
}

fn req_i64(v: &Value, ctx: &str) -> Result<i64> {
    v.as_i64().ok_or_else(|| invalid(ctx, "expected integer"))
}

fn req_u64(v: &Value, ctx: &str) -> Result<u64> {
    let n = req_i64(v, ctx)?;
    u64::try_from(n).map_err(|_| invalid(ctx, format!("expected non-negative integer, got {n}")))
}

fn req_bool(v: &Value, ctx: &str) -> Result<bool> {
    v.as_bool().ok_or_else(|| invalid(ctx, "expected boolean"))
}

fn req_f64(v: &Value, ctx: &str) -> Result<f64> {
    let f = v.as_f64().ok_or_else(|| invalid(ctx, "expected number"))?;
    if !f.is_finite() {
        return Err(invalid(ctx, format!("expected finite number, got {f}")));
    }
    Ok(f)
}

fn opt_str(v: &Value, ctx: &str) -> Result<Option<String>> {
    if v.is_null() {
        Ok(None)
    } else {
        Ok(Some(req_str(v, ctx)?))
    }
}

fn opt_u64(v: &Value, ctx: &str) -> Result<Option<u64>> {
    if v.is_null() {
        Ok(None)
    } else {
        Ok(Some(req_u64(v, ctx)?))
    }
}

fn opt_u32(v: &Value, ctx: &str) -> Result<Option<u32>> {
    if v.is_null() {
        Ok(None)
    } else {
        let n = req_u64(v, ctx)?;
        Ok(Some(
            u32::try_from(n).map_err(|_| invalid(ctx, "u32 out of range"))?,
        ))
    }
}

fn req_array<'a>(v: &'a Value, ctx: &str) -> Result<&'a Vec<Value>> {
    v.as_array().ok_or_else(|| invalid(ctx, "expected array"))
}

fn id<T>(v: &Value, ctx: &str, f: impl Fn(u64) -> T) -> Result<T> {
    Ok(f(req_u64(v, ctx)?))
}

/// ドキュメントをプロジェクト JSON 値へ変換する。
pub fn document_to_json(doc: &Document) -> Value {
    let tempo = doc.tempo_map();
    let media: Vec<Value> = doc
        .media_store()
        .ids()
        .filter_map(|mid| {
            let rec = doc.media_store().get(mid)?;
            let bytes = doc.media_store().bytes(mid)?;
            Some(json!({
                "id": mid.to_hex(),
                "original_name": rec.original_name(),
                "source_path": rec.source_path(),
                "sample_rate": rec.sample_rate(),
                "channels": rec.channels(),
                "frame_count": rec.frame_count(),
                "byte_len": rec.byte_len(),
                "data_base64": crate::hash::base64_encode(bytes),
            }))
        })
        .collect();

    json!({
        "format": DOCUMENT_PROJECT_FORMAT,
        "version": DOCUMENT_PROJECT_VERSION,
        "title": doc.title(),
        "revision": doc.revision(),
        "tempo_map": {
            "sample_rate": tempo.sample_rate().get(),
            "events": tempo.events().iter().map(|e| json!({
                "tick": e.tick.get(),
                "micro_bpm": e.bpm.micro(),
            })).collect::<Vec<_>>(),
        },
        "media": media,
        "master": {
            "gain_db": doc.master_gain_db(),
        },
        "tracks": doc.tracks().map(|t| json!({
            "id": t.id().as_u64(),
            "name": t.name(),
            "muted": t.muted(),
            "solo": t.solo(),
            "gain_db": t.gain_db(),
            "pan": t.pan(),
            "version": t.version(),
        })).collect::<Vec<_>>(),
        "clips": doc.clips().map(|c| {
            let kind = match c.kind() {
                ClipKind::Audio { media_id } => json!({"type": "audio", "media_id": media_id.to_hex()}),
                ClipKind::Midi => json!({"type": "midi"}),
            };
            json!({
                "id": c.id().as_u64(),
                "name": c.name(),
                "kind": kind,
                "version": c.version(),
            })
        }).collect::<Vec<_>>(),
        "regions": doc.regions().map(|r| json!({
            "id": r.id().as_u64(),
            "track_id": r.track_id().as_u64(),
            "clip_id": r.clip_id().as_u64(),
            "name": r.name(),
            "start_sample": r.start_sample().get(),
            "offset_samples": r.offset_samples().get(),
            "length_samples": r.length_samples(),
            "fade_in_samples": r.fade_in_samples(),
            "fade_out_samples": r.fade_out_samples(),
            "version": r.version(),
        })).collect::<Vec<_>>(),
        "notes": doc.notes().map(|n| json!({
            "id": n.id().as_u64(),
            "clip_id": n.clip_id().as_u64(),
            "start_tick": n.start_tick().get(),
            "length_ticks": n.length_ticks(),
            "pitch": n.pitch(),
            "velocity": n.velocity(),
            "version": n.version(),
        })).collect::<Vec<_>>(),
        "markers": doc.markers().map(|m| json!({
            "id": m.id().as_u64(),
            "name": m.name(),
            "tick": m.tick().get(),
            "version": m.version(),
        })).collect::<Vec<_>>(),
        "automation_lanes": doc.lanes().map(|l| json!({
            "id": l.id().as_u64(),
            "track_id": l.track_id().as_u64(),
            "parameter": l.parameter(),
            "version": l.version(),
            "points": l.points().iter().map(|p| json!({
                "id": p.id().as_u64(),
                "tick": p.tick().get(),
                "value": p.value(),
                "version": p.version(),
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

/// プロジェクト JSON 値からドキュメントを構築する。検証に失敗すれば何も構築されない。
pub fn document_from_json(v: &Value) -> Result<Document> {
    let ctx = "project document";
    let obj = req_obj(v, ctx)?;
    if req_str(req(obj, "format", ctx)?, ctx)? != DOCUMENT_PROJECT_FORMAT {
        return Err(invalid(ctx, "format is not kss-document"));
    }
    let version = req_u64(req(obj, "version", ctx)?, ctx)?;
    if version != DOCUMENT_PROJECT_VERSION {
        return Err(invalid(
            ctx,
            format!("unsupported version {version} (expected {DOCUMENT_PROJECT_VERSION})"),
        ));
    }
    let title = req_str(req(obj, "title", ctx)?, ctx)?;
    let revision = req_u64(req(obj, "revision", ctx)?, ctx)?;

    let tempo_obj = req(obj, "tempo_map", ctx)?;
    let sample_rate =
        SampleRate::new(req_u64(req(req_obj(tempo_obj, ctx)?, "sample_rate", ctx)?, ctx)? as u32)
            .map_err(|e| invalid(ctx, e))?;
    let mut events = Vec::new();
    for e in req_array(req(req_obj(tempo_obj, ctx)?, "events", ctx)?, ctx)? {
        let eo = req_obj(e, "tempo event")?;
        let tick = TickPos(req_i64(req(eo, "tick", "tempo event")?, "tempo event")?);
        let bpm = MicroBpm::new(req_i64(
            req(eo, "micro_bpm", "tempo event")?,
            "tempo event",
        )?)
        .map_err(|e| invalid(ctx, e))?;
        events.push(TempoEvent { tick, bpm });
    }
    let tempo_map = TempoMap::from_events(sample_rate, events).map_err(|e| invalid(ctx, e))?;

    let mut doc = Document::new_restored(title, revision, tempo_map);
    // マスターバス（旧ドキュメントには無いので省略時は 0 dB）。
    if let Some(master) = obj.get("master")
        && !master.is_null()
    {
        let mo = req_obj(master, "master bus")?;
        let gain_db = req_f64(req(mo, "gain_db", "master bus")?, "master bus")?;
        validate_gain_db(gain_db).map_err(|e| invalid("master bus", e))?;
        doc.set_master_gain_db(gain_db);
    }

    // メディア（ハッシュ検証付きで先に取り込む）。
    let mut media_frames: std::collections::BTreeMap<MediaId, Option<u64>> =
        std::collections::BTreeMap::new();
    for m in req_array(req(obj, "media", ctx)?, ctx)? {
        let mo = req_obj(m, "media")?;
        let mctx = "media";
        let id_hex = req_str(req(mo, "id", mctx)?, mctx)?;
        let expected = MediaId::parse_hex(&id_hex).map_err(|e| invalid(mctx, e))?;
        let data = req(mo, "data_base64", mctx)
            .and_then(|v| req_str(v, mctx))
            .map_err(|_| {
                invalid(
                    mctx,
                    format!(
                        "media {id_hex} has no embedded data (resolve the external file first)"
                    ),
                )
            })?;
        let bytes =
            base64_decode(&data).map_err(|e| invalid(mctx, format!("media {id_hex}: {e}")))?;
        let byte_len = req_u64(req(mo, "byte_len", mctx)?, mctx)?;
        if byte_len != bytes.len() as u64 {
            return Err(invalid(
                mctx,
                format!(
                    "media {id_hex} byte_len {byte_len} != actual {}",
                    bytes.len()
                ),
            ));
        }
        let sample_rate_m = opt_u32(req(mo, "sample_rate", mctx)?, mctx)?;
        let channels = req_u64(req(mo, "channels", mctx)?, mctx)?;
        let channels =
            u16::try_from(channels).map_err(|_| invalid(mctx, "channels out of range"))?;
        let frame_count = opt_u64(req(mo, "frame_count", mctx)?, mctx)?;
        let source_path = opt_str(req(mo, "source_path", mctx)?, mctx)?;
        let original_name = req_str(req(mo, "original_name", mctx)?, mctx)?;
        doc.media_store_mut().restore_entry(
            expected,
            source_path,
            original_name,
            sample_rate_m,
            channels,
            frame_count,
            bytes,
        )?;
        media_frames.insert(expected, frame_count);
    }

    // トラック。
    for t in req_array(req(obj, "tracks", ctx)?, ctx)? {
        let tc = "track";
        let to = req_obj(t, tc)?;
        let tid = id(req(to, "id", tc)?, tc, TrackId)?;
        let mut track = Track::new(tid, req_str(req(to, "name", tc)?, tc)?);
        track.set_muted(req_bool(req(to, "muted", tc)?, tc)?);
        track.set_solo(req_bool(req(to, "solo", tc)?, tc)?);
        // ゲイン・パンは後方互換のため省略時 0 / 中央として読む。
        if let Some(v) = to.get("gain_db")
            && !v.is_null()
        {
            let gain_db = req_f64(v, tc)?;
            validate_gain_db(gain_db).map_err(|e| invalid(tc, e))?;
            track.set_gain_db(gain_db);
        }
        if let Some(v) = to.get("pan")
            && !v.is_null()
        {
            let pan = req_f64(v, tc)?;
            validate_pan(pan).map_err(|e| invalid(tc, e))?;
            track.set_pan(pan);
        }
        track.set_version(req_u64(req(to, "version", tc)?, tc)?);
        if doc.track(tid).is_some() {
            return Err(CoreError::DuplicateId(format!(
                "track {} duplicated",
                tid.as_u64()
            )));
        }
        doc.insert_track(track);
    }

    // クリップ。
    for c in req_array(req(obj, "clips", ctx)?, ctx)? {
        let cc = "clip";
        let co = req_obj(c, cc)?;
        let cid = id(req(co, "id", cc)?, cc, ClipId)?;
        let name = req_str(req(co, "name", cc)?, cc)?;
        let kind_obj = req_obj(req(co, "kind", cc)?, cc)?;
        let kind = match req_str(req(kind_obj, "type", cc)?, cc)?.as_str() {
            "audio" => {
                let hex = req_str(req(kind_obj, "media_id", cc)?, cc)?;
                let media_id = MediaId::parse_hex(&hex).map_err(|e| invalid(cc, e))?;
                if !doc.media_store().contains(media_id) {
                    return Err(CoreError::MediaNotFound(media_id));
                }
                ClipKind::Audio { media_id }
            }
            "midi" => ClipKind::Midi,
            other => return Err(invalid(cc, format!("unknown clip kind {other:?}"))),
        };
        let mut clip = match kind {
            ClipKind::Audio { media_id } => Clip::audio(cid, name, media_id),
            ClipKind::Midi => Clip::midi(cid, name),
        };
        clip.set_version(req_u64(req(co, "version", cc)?, cc)?);
        if doc.clip(cid).is_some() {
            return Err(CoreError::DuplicateId(format!(
                "clip {} duplicated",
                cid.as_u64()
            )));
        }
        doc.insert_clip(clip);
    }

    // リージョン。
    for r in req_array(req(obj, "regions", ctx)?, ctx)? {
        let rc = "region";
        let ro = req_obj(r, rc)?;
        let rid = id(req(ro, "id", rc)?, rc, RegionId)?;
        let tid = id(req(ro, "track_id", rc)?, rc, TrackId)?;
        let cid = id(req(ro, "clip_id", rc)?, rc, ClipId)?;
        if doc.track(tid).is_none() {
            return Err(CoreError::TrackNotFound(tid));
        }
        let clip = doc.clip(cid).ok_or(CoreError::ClipNotFound(cid))?;
        let offset = req_i64(req(ro, "offset_samples", rc)?, rc)?;
        let length = req_u64(req(ro, "length_samples", rc)?, rc)?;
        let audio_media = match clip.kind() {
            ClipKind::Audio { media_id } => Some(media_id),
            ClipKind::Midi => None,
        };
        if let Some(frames) = audio_media
            .and_then(|m| media_frames.get(&m).copied())
            .flatten()
        {
            let end = (offset.max(0) as u64).saturating_add(length);
            if end > frames {
                return Err(invalid(
                    rc,
                    format!(
                        "region {} range {offset}..{end} exceeds media frames {frames}",
                        rid.as_u64()
                    ),
                ));
            }
        }
        let mut region = Region::new(
            rid,
            tid,
            cid,
            req_str(req(ro, "name", rc)?, rc)?,
            SamplePos(req_i64(req(ro, "start_sample", rc)?, rc)?),
            SamplePos(offset),
            length,
            req_u64(req(ro, "fade_in_samples", rc)?, rc)?,
            req_u64(req(ro, "fade_out_samples", rc)?, rc)?,
        )?;
        region.set_version(req_u64(req(ro, "version", rc)?, rc)?);
        if doc.region(rid).is_some() {
            return Err(CoreError::DuplicateId(format!(
                "region {} duplicated",
                rid.as_u64()
            )));
        }
        doc.insert_region(region);
    }

    // ノート。
    for n in req_array(req(obj, "notes", ctx)?, ctx)? {
        let nc = "note";
        let no = req_obj(n, nc)?;
        let nid = id(req(no, "id", nc)?, nc, NoteId)?;
        let cid = id(req(no, "clip_id", nc)?, nc, ClipId)?;
        let clip = doc.clip(cid).ok_or(CoreError::ClipNotFound(cid))?;
        if clip.kind() != ClipKind::Midi {
            return Err(invalid(
                nc,
                format!(
                    "note {} belongs to non-MIDI clip {}",
                    nid.as_u64(),
                    cid.as_u64()
                ),
            ));
        }
        let pitch_u = req_u64(req(no, "pitch", nc)?, nc)?;
        let pitch = u8::try_from(pitch_u).map_err(|_| invalid(nc, "pitch out of range"))?;
        let vel_u = req_u64(req(no, "velocity", nc)?, nc)?;
        let velocity = u8::try_from(vel_u).map_err(|_| invalid(nc, "velocity out of range"))?;
        let mut note = Note::new(
            nid,
            cid,
            TickPos(req_i64(req(no, "start_tick", nc)?, nc)?),
            req_u64(req(no, "length_ticks", nc)?, nc)?,
            pitch,
            velocity,
        )?;
        note.set_version(req_u64(req(no, "version", nc)?, nc)?);
        if doc.note(nid).is_some() {
            return Err(CoreError::DuplicateId(format!(
                "note {} duplicated",
                nid.as_u64()
            )));
        }
        doc.insert_note(note);
    }

    // マーカー。
    for m in req_array(req(obj, "markers", ctx)?, ctx)? {
        let mc = "marker";
        let mo = req_obj(m, mc)?;
        let mid = id(req(mo, "id", mc)?, mc, MarkerId)?;
        let mut marker = Marker::new(
            mid,
            req_str(req(mo, "name", mc)?, mc)?,
            TickPos(req_i64(req(mo, "tick", mc)?, mc)?),
        );
        marker.set_version(req_u64(req(mo, "version", mc)?, mc)?);
        if doc.marker(mid).is_some() {
            return Err(CoreError::DuplicateId(format!(
                "marker {} duplicated",
                mid.as_u64()
            )));
        }
        doc.insert_marker(marker);
    }

    // オートメーション・レーン。
    for l in req_array(req(obj, "automation_lanes", ctx)?, ctx)? {
        let lc = "automation lane";
        let lo = req_obj(l, lc)?;
        let lid = id(req(lo, "id", lc)?, lc, crate::model::AutomationLaneId)?;
        let tid = id(req(lo, "track_id", lc)?, lc, TrackId)?;
        if doc.track(tid).is_none() {
            return Err(CoreError::TrackNotFound(tid));
        }
        let mut points = Vec::new();
        for p in req_array(req(lo, "points", lc)?, lc)? {
            let pc = "automation point";
            let po = req_obj(p, pc)?;
            let pid = id(req(po, "id", pc)?, pc, AutomationPointId)?;
            let mut point = AutomationPoint::new(
                pid,
                TickPos(req_i64(req(po, "tick", pc)?, pc)?),
                req_f64(req(po, "value", pc)?, pc)?,
            )?;
            point.set_version(req_u64(req(po, "version", pc)?, pc)?);
            points.push(point);
        }
        let mut lane =
            AutomationLane::new(lid, tid, req_str(req(lo, "parameter", lc)?, lc)?, points)?;
        lane.set_version(req_u64(req(lo, "version", lc)?, lc)?);
        if doc.lane(lid).is_some() {
            return Err(CoreError::DuplicateId(format!(
                "automation lane {} duplicated",
                lid.as_u64()
            )));
        }
        doc.insert_lane(lane);
    }

    doc.reset_allocators_above_max();
    doc.media_store().verify_all()?;
    Ok(doc)
}

/// ドキュメントをプロジェクト JSON 文字列へ変換する。
pub fn document_to_json_string(doc: &Document) -> Result<String> {
    serde_json::to_string_pretty(&document_to_json(doc)).map_err(|e| invalid("project document", e))
}

/// プロジェクト JSON 文字列からドキュメントを構築する。
pub fn document_from_json_str(s: &str) -> Result<Document> {
    let v: Value = serde_json::from_str(s)
        .map_err(|e| invalid("project document", format!("invalid JSON: {e}")))?;
    document_from_json(&v)
}
