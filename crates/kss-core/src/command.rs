//! コマンドベース Undo/Redo。
//!
//! すべての編集は [`Command`] として実行され、実行時に検証済みの前方／後方プリミティブ
//! 列（エンティティ単位のスナップショット。ドキュメント全体の複製ではない）が履歴に積まれる。
//! Undo は後方プリミティブ列、Redo は前方プリミティブ列を適用することで状態を再現する。
//! Undo/Redo でもドキュメント・リビジョンは進み、エンティティ版はスナップショット値へ
//! 戻る（「その版の状態へ戻る」という意味）。新たなコマンド実行で Redo 履歴は破棄される。
//!
//! 削除コマンドの級聯削除:
//! - トラック削除は、その上のリージョンとオートメーションレーンも併せて削除する。
//! - クリップ削除は、そのクリップを参照するリージョンとクリップ内ノートも併せて削除する。
//!   いずれも Undo で元のエンティティ（版を含む）が復元される。

use crate::error::{CoreError, Result};
use crate::media::MediaId;
use crate::model::{
    AutomationLane, AutomationLaneId, AutomationPoint, AutomationPointId, Clip, ClipId, ClipKind,
    Document, Marker, MarkerId, Note, NoteId, Region, RegionId, Track, TrackId,
    validate_automation_value, validate_gain_db, validate_note_params, validate_pan,
    validate_region_params,
};
use crate::time::{MicroBpm, SamplePos, TempoMap, TickPos};

/// 編集コマンド。データのみを持ち、実行は [`History::execute`] が検証付きで行う。
#[derive(Debug, Clone)]
pub enum Command {
    /// トラックを追加する。
    AddTrack(Track),
    /// トラックを、その上のリージョン・レーンごと削除する。
    RemoveTrack(TrackId),
    /// トラックの名前・ミュート・ソロを変更する。
    UpdateTrack {
        /// 対象トラック。
        id: TrackId,
        /// 新しい名前。
        name: String,
        /// 新しいミュート状態。
        muted: bool,
        /// 新しいソロ状態。
        solo: bool,
    },
    /// トラックの音量（dB）とパンを変更する。
    SetTrackMix {
        /// 対象トラック。
        id: TrackId,
        /// 新しい音量（dB）。
        gain_db: f64,
        /// 新しいパン（-1..=1）。
        pan: f64,
    },
    /// マスターバス音量（dB）を変更する。
    SetMasterGain {
        /// 新しいマスター音量（dB）。
        gain_db: f64,
    },
    /// クリップを追加する。オーディオクリップのメディアはストアに存在しなければならない。
    AddClip(Clip),
    /// クリップを、参照するリージョンと内包ノートごと削除する。
    RemoveClip(ClipId),
    /// クリップの名前を変更する。
    RenameClip {
        /// 対象クリップ。
        id: ClipId,
        /// 新しい名前。
        name: String,
    },
    /// オーディオクリップの参照先メディアを変更する。MIDI クリップには使えない。
    SetClipMedia {
        /// 対象クリップ。
        id: ClipId,
        /// 新しいメディア。
        media_id: MediaId,
    },
    /// リージョンを追加する。トラックとクリップが存在しなければならない。
    AddRegion(Region),
    /// リージョンを削除する。
    RemoveRegion(RegionId),
    /// リージョンの配置・トリム・フェードを変更する。
    UpdateRegion {
        /// 対象リージョン。
        id: RegionId,
        /// 新しい開始サンプル。
        start_sample: SamplePos,
        /// 新しいクリップ内オフセット。
        offset_samples: SamplePos,
        /// 新しい長さ。
        length_samples: u64,
        /// 新しい頭フェード長。
        fade_in_samples: u64,
        /// 新しい末尾フェード長。
        fade_out_samples: u64,
    },
    /// リージョンを別トラック／別開始位置へ移動する。
    MoveRegion {
        /// 対象リージョン。
        id: RegionId,
        /// 移動先トラック。
        track_id: TrackId,
        /// 新しいタイムライン開始サンプル。
        start_sample: SamplePos,
    },
    /// リージョンを指定位置で 2 つに分割する（元は左側、新 ID が右側）。
    SplitRegion {
        /// 対象リージョン。
        id: RegionId,
        /// 右側リージョンの新 ID。
        new_region_id: RegionId,
        /// 分割位置（タイムラインのサンプル、start < at < end）。
        at_sample: SamplePos,
    },
    /// リージョンの名前を変更する。
    RenameRegion {
        /// 対象リージョン。
        id: RegionId,
        /// 新しい名前。
        name: String,
    },
    /// ノートを追加する。クリップは MIDI でなければならない。
    AddNote(Note),
    /// ノートを削除する。
    RemoveNote(NoteId),
    /// ノートの位置・長さ・音高・ベロシティを変更する。
    UpdateNote {
        /// 対象ノート。
        id: NoteId,
        /// 新しい開始ティック。
        start_tick: TickPos,
        /// 新しい長さ。
        length_ticks: u64,
        /// 新しい音高。
        pitch: u8,
        /// 新しいベロシティ。
        velocity: u8,
    },
    /// マーカーを追加する。
    AddMarker(Marker),
    /// マーカーを削除する。
    RemoveMarker(MarkerId),
    /// マーカーの名前・位置を変更する。
    UpdateMarker {
        /// 対象マーカー。
        id: MarkerId,
        /// 新しい名前。
        name: String,
        /// 新しいティック位置。
        tick: TickPos,
    },
    /// オートメーション・レーンを追加する。トラックが存在しなければならない。
    AddAutomationLane(AutomationLane),
    /// レーンを削除する。
    RemoveAutomationLane(AutomationLaneId),
    /// レーンにポイントを追加する。
    AddAutomationPoint {
        /// 対象レーン。
        lane_id: AutomationLaneId,
        /// 追加するポイント。
        point: AutomationPoint,
    },
    /// レーンからポイントを削除する。
    RemoveAutomationPoint {
        /// 対象レーン。
        lane_id: AutomationLaneId,
        /// 対象ポイント。
        point_id: AutomationPointId,
    },
    /// レーンのポイントの位置・値を変更する。
    UpdateAutomationPoint {
        /// 対象レーン。
        lane_id: AutomationLaneId,
        /// 対象ポイント。
        point_id: AutomationPointId,
        /// 新しいティック位置。
        tick: TickPos,
        /// 新しい値。
        value: f64,
    },
    /// テンポイベントを追加・置換する。
    UpsertTempoEvent {
        /// イベントのティック位置。
        tick: TickPos,
        /// テンポ。
        bpm: MicroBpm,
    },
    /// テンポイベントを削除する（ティック 0 は削除不可）。
    RemoveTempoEvent {
        /// イベントのティック位置。
        tick: TickPos,
    },
}

impl Command {
    /// 履歴表示用の短いラベル。
    pub fn label(&self) -> String {
        match self {
            Command::AddTrack(t) => format!("add track {}", t.id().as_u64()),
            Command::RemoveTrack(id) => format!("remove track {}", id.as_u64()),
            Command::UpdateTrack { id, .. } => format!("update track {}", id.as_u64()),
            Command::SetTrackMix { id, .. } => format!("mix track {}", id.as_u64()),
            Command::SetMasterGain { .. } => "set master gain".to_string(),
            Command::AddClip(c) => format!("add clip {}", c.id().as_u64()),
            Command::RemoveClip(id) => format!("remove clip {}", id.as_u64()),
            Command::RenameClip { id, .. } => format!("rename clip {}", id.as_u64()),
            Command::SetClipMedia { id, .. } => format!("set clip media {}", id.as_u64()),
            Command::AddRegion(r) => format!("add region {}", r.id().as_u64()),
            Command::RemoveRegion(id) => format!("remove region {}", id.as_u64()),
            Command::UpdateRegion { id, .. } => format!("update region {}", id.as_u64()),
            Command::MoveRegion { id, .. } => format!("move region {}", id.as_u64()),
            Command::SplitRegion { id, .. } => format!("split region {}", id.as_u64()),
            Command::RenameRegion { id, .. } => format!("rename region {}", id.as_u64()),
            Command::AddNote(n) => format!("add note {}", n.id().as_u64()),
            Command::RemoveNote(id) => format!("remove note {}", id.as_u64()),
            Command::UpdateNote { id, .. } => format!("update note {}", id.as_u64()),
            Command::AddMarker(m) => format!("add marker {}", m.id().as_u64()),
            Command::RemoveMarker(id) => format!("remove marker {}", id.as_u64()),
            Command::UpdateMarker { id, .. } => format!("update marker {}", id.as_u64()),
            Command::AddAutomationLane(l) => {
                format!("add automation lane {}", l.id().as_u64())
            }
            Command::RemoveAutomationLane(id) => {
                format!("remove automation lane {}", id.as_u64())
            }
            Command::AddAutomationPoint { lane_id, point } => format!(
                "add automation point {} to lane {}",
                point.id().as_u64(),
                lane_id.as_u64()
            ),
            Command::RemoveAutomationPoint { lane_id, point_id } => format!(
                "remove automation point {} from lane {}",
                point_id.as_u64(),
                lane_id.as_u64()
            ),
            Command::UpdateAutomationPoint {
                lane_id, point_id, ..
            } => format!(
                "update automation point {} in lane {}",
                point_id.as_u64(),
                lane_id.as_u64()
            ),
            Command::UpsertTempoEvent { tick, .. } => {
                format!("upsert tempo event at tick {}", tick.get())
            }
            Command::RemoveTempoEvent { tick } => {
                format!("remove tempo event at tick {}", tick.get())
            }
        }
    }
}

/// 検証済みの原子操作（履歴に積む単位）。スナップショットを含むため Undo/Redo が可能。
#[derive(Debug, Clone)]
enum Primitive {
    UpsertTrack(Track),
    DeleteTrack(TrackId),
    UpsertClip(Clip),
    DeleteClip(ClipId),
    UpsertRegion(Region),
    DeleteRegion(RegionId),
    UpsertNote(Note),
    DeleteNote(NoteId),
    UpsertMarker(Marker),
    DeleteMarker(MarkerId),
    UpsertLane(AutomationLane),
    DeleteLane(AutomationLaneId),
    SetTempoMap(TempoMap),
    SetMasterGain(f64),
}

fn apply_primitive(doc: &mut Document, p: &Primitive) {
    match p {
        Primitive::UpsertTrack(t) => doc.insert_track(t.clone()),
        Primitive::DeleteTrack(id) => doc.remove_track_raw(*id),
        Primitive::UpsertClip(c) => doc.insert_clip(c.clone()),
        Primitive::DeleteClip(id) => doc.remove_clip_raw(*id),
        Primitive::UpsertRegion(r) => doc.insert_region(r.clone()),
        Primitive::DeleteRegion(id) => doc.remove_region_raw(*id),
        Primitive::UpsertNote(n) => doc.insert_note(n.clone()),
        Primitive::DeleteNote(id) => doc.remove_note_raw(*id),
        Primitive::UpsertMarker(m) => doc.insert_marker(m.clone()),
        Primitive::DeleteMarker(id) => doc.remove_marker_raw(*id),
        Primitive::UpsertLane(l) => doc.insert_lane(l.clone()),
        Primitive::DeleteLane(id) => doc.remove_lane_raw(*id),
        Primitive::SetTempoMap(m) => doc.set_tempo_map(m.clone()),
        Primitive::SetMasterGain(g) => doc.set_master_gain_db(*g),
    }
}

fn bumped(version: u64) -> u64 {
    version.saturating_add(1)
}

/// コマンドを検証し、(前方, 後方) プリミティブ列を組み立てる。適用はまだ行わないため、
/// 検証エラーの場合はドキュメントが一切変更されない。
fn plan(doc: &Document, cmd: &Command) -> Result<(Vec<Primitive>, Vec<Primitive>)> {
    match cmd {
        Command::AddTrack(track) => {
            if doc.track(track.id()).is_some() {
                return Err(CoreError::DuplicateId(format!(
                    "track {} already exists",
                    track.id().as_u64()
                )));
            }
            let mut t = track.clone();
            t.set_version(1);
            Ok((
                vec![Primitive::UpsertTrack(t)],
                vec![Primitive::DeleteTrack(track.id())],
            ))
        }
        Command::RemoveTrack(id) => {
            let track = doc.track(*id).ok_or(CoreError::TrackNotFound(*id))?.clone();
            let regions: Vec<Region> = doc
                .regions_map()
                .values()
                .filter(|r| r.track_id() == *id)
                .cloned()
                .collect();
            let lanes: Vec<AutomationLane> = doc
                .lanes_map()
                .values()
                .filter(|l| l.track_id() == *id)
                .cloned()
                .collect();
            let mut forward = Vec::new();
            for r in &regions {
                forward.push(Primitive::DeleteRegion(r.id()));
            }
            for l in &lanes {
                forward.push(Primitive::DeleteLane(l.id()));
            }
            forward.push(Primitive::DeleteTrack(*id));
            let mut inverse = vec![Primitive::UpsertTrack(track)];
            inverse.extend(regions.iter().cloned().map(Primitive::UpsertRegion));
            inverse.extend(lanes.iter().cloned().map(Primitive::UpsertLane));
            Ok((forward, inverse))
        }
        Command::UpdateTrack {
            id,
            name,
            muted,
            solo,
        } => {
            let old = doc.track(*id).ok_or(CoreError::TrackNotFound(*id))?.clone();
            let mut new = old.clone();
            new.set_name(name.clone());
            new.set_muted(*muted);
            new.set_solo(*solo);
            new.set_version(bumped(old.version()));
            Ok((
                vec![Primitive::UpsertTrack(new)],
                vec![Primitive::UpsertTrack(old)],
            ))
        }
        Command::SetTrackMix { id, gain_db, pan } => {
            validate_gain_db(*gain_db)?;
            validate_pan(*pan)?;
            let old = doc.track(*id).ok_or(CoreError::TrackNotFound(*id))?.clone();
            let mut new = old.clone();
            new.set_gain_db(*gain_db);
            new.set_pan(*pan);
            new.set_version(bumped(old.version()));
            Ok((
                vec![Primitive::UpsertTrack(new)],
                vec![Primitive::UpsertTrack(old)],
            ))
        }
        Command::SetMasterGain { gain_db } => {
            validate_gain_db(*gain_db)?;
            let old = doc.master_gain_db();
            if old == *gain_db {
                // 同一値でもコマンドとしては履歴に積む（Undo で同値に戻る）。
            }
            Ok((
                vec![Primitive::SetMasterGain(*gain_db)],
                vec![Primitive::SetMasterGain(old)],
            ))
        }
        Command::MoveRegion {
            id,
            track_id,
            start_sample,
        } => {
            let old = doc
                .region(*id)
                .ok_or(CoreError::RegionNotFound(*id))?
                .clone();
            if doc.track(*track_id).is_none() {
                return Err(CoreError::TrackNotFound(*track_id));
            }
            // Region の track_id には直接 setter がないため、再構築して差し替える。
            let mut moved = Region::new(
                old.id(),
                *track_id,
                old.clip_id(),
                old.name(),
                *start_sample,
                old.offset_samples(),
                old.length_samples(),
                old.fade_in_samples(),
                old.fade_out_samples(),
            )?;
            moved.set_version(bumped(old.version()));
            let new = moved;
            Ok((
                vec![Primitive::UpsertRegion(new)],
                vec![Primitive::UpsertRegion(old)],
            ))
        }
        Command::SplitRegion {
            id,
            new_region_id,
            at_sample,
        } => {
            let old = doc
                .region(*id)
                .ok_or(CoreError::RegionNotFound(*id))?
                .clone();
            if doc.region(*new_region_id).is_some() {
                return Err(CoreError::DuplicateId(format!(
                    "region {} already exists",
                    new_region_id.as_u64()
                )));
            }
            if *new_region_id == *id {
                return Err(CoreError::InvalidRegion(
                    "split source and destination region IDs must differ".into(),
                ));
            }
            let start = old.start_sample().get();
            let end = old.end_sample().get();
            let at = at_sample.get();
            if at <= start || at >= end {
                return Err(CoreError::InvalidRegion(format!(
                    "split point {at} must be strictly inside region {start}..{end}"
                )));
            }
            let left_len = (at - start) as u64;
            let right_len = old.length_samples() - left_len;
            let mut left = old.clone();
            left.set_length_samples(left_len);
            left.set_fade_in_samples(old.fade_in_samples().min(left_len));
            left.set_fade_out_samples(old.fade_out_samples().min(left_len));
            left.set_version(bumped(old.version()));
            let right_offset = old.offset_samples().get().saturating_add(left_len as i64);
            let mut right = Region::new(
                *new_region_id,
                old.track_id(),
                old.clip_id(),
                old.name(),
                *at_sample,
                SamplePos(right_offset),
                right_len,
                old.fade_in_samples().min(right_len),
                old.fade_out_samples().min(right_len),
            )?;
            right.set_version(1);
            Ok((
                vec![
                    Primitive::UpsertRegion(left),
                    Primitive::UpsertRegion(right),
                ],
                vec![
                    Primitive::UpsertRegion(old),
                    Primitive::DeleteRegion(*new_region_id),
                ],
            ))
        }
        Command::AddClip(clip) => {
            if doc.clip(clip.id()).is_some() {
                return Err(CoreError::DuplicateId(format!(
                    "clip {} already exists",
                    clip.id().as_u64()
                )));
            }
            match clip.kind() {
                ClipKind::Audio { media_id } if !doc.media_store().contains(media_id) => {
                    return Err(CoreError::MediaNotFound(media_id));
                }
                _ => {}
            }
            let mut c = clip.clone();
            c.set_version(1);
            Ok((
                vec![Primitive::UpsertClip(c)],
                vec![Primitive::DeleteClip(clip.id())],
            ))
        }
        Command::RemoveClip(id) => {
            let clip = doc.clip(*id).ok_or(CoreError::ClipNotFound(*id))?.clone();
            let regions: Vec<Region> = doc
                .regions_map()
                .values()
                .filter(|r| r.clip_id() == *id)
                .cloned()
                .collect();
            let notes: Vec<Note> = doc
                .notes_map()
                .values()
                .filter(|n| n.clip_id() == *id)
                .cloned()
                .collect();
            let mut forward = Vec::new();
            for n in &notes {
                forward.push(Primitive::DeleteNote(n.id()));
            }
            for r in &regions {
                forward.push(Primitive::DeleteRegion(r.id()));
            }
            forward.push(Primitive::DeleteClip(*id));
            let mut inverse = vec![Primitive::UpsertClip(clip)];
            inverse.extend(notes.iter().cloned().map(Primitive::UpsertNote));
            inverse.extend(regions.iter().cloned().map(Primitive::UpsertRegion));
            Ok((forward, inverse))
        }
        Command::RenameClip { id, name } => {
            let old = doc.clip(*id).ok_or(CoreError::ClipNotFound(*id))?.clone();
            let mut new = old.clone();
            new.set_name(name.clone());
            new.set_version(bumped(old.version()));
            Ok((
                vec![Primitive::UpsertClip(new)],
                vec![Primitive::UpsertClip(old)],
            ))
        }
        Command::SetClipMedia { id, media_id } => {
            let old = doc.clip(*id).ok_or(CoreError::ClipNotFound(*id))?.clone();
            if !matches!(old.kind(), ClipKind::Audio { .. }) {
                return Err(CoreError::InvalidInput(format!(
                    "clip {} is not an audio clip",
                    id.as_u64()
                )));
            }
            if !doc.media_store().contains(*media_id) {
                return Err(CoreError::MediaNotFound(*media_id));
            }
            let mut new = old.clone();
            new.set_kind(ClipKind::Audio {
                media_id: *media_id,
            });
            new.set_version(bumped(old.version()));
            Ok((
                vec![Primitive::UpsertClip(new)],
                vec![Primitive::UpsertClip(old)],
            ))
        }
        Command::AddRegion(region) => {
            if doc.region(region.id()).is_some() {
                return Err(CoreError::DuplicateId(format!(
                    "region {} already exists",
                    region.id().as_u64()
                )));
            }
            if doc.track(region.track_id()).is_none() {
                return Err(CoreError::TrackNotFound(region.track_id()));
            }
            if doc.clip(region.clip_id()).is_none() {
                return Err(CoreError::ClipNotFound(region.clip_id()));
            }
            validate_region_params(
                region.offset_samples(),
                region.length_samples(),
                region.fade_in_samples(),
                region.fade_out_samples(),
            )?;
            let mut r = region.clone();
            r.set_version(1);
            Ok((
                vec![Primitive::UpsertRegion(r)],
                vec![Primitive::DeleteRegion(region.id())],
            ))
        }
        Command::RemoveRegion(id) => {
            let old = doc
                .region(*id)
                .ok_or(CoreError::RegionNotFound(*id))?
                .clone();
            Ok((
                vec![Primitive::DeleteRegion(*id)],
                vec![Primitive::UpsertRegion(old)],
            ))
        }
        Command::UpdateRegion {
            id,
            start_sample,
            offset_samples,
            length_samples,
            fade_in_samples,
            fade_out_samples,
        } => {
            let old = doc
                .region(*id)
                .ok_or(CoreError::RegionNotFound(*id))?
                .clone();
            validate_region_params(
                *offset_samples,
                *length_samples,
                *fade_in_samples,
                *fade_out_samples,
            )?;
            let mut new = old.clone();
            new.set_start_sample(*start_sample);
            new.set_offset_samples(*offset_samples);
            new.set_length_samples(*length_samples);
            new.set_fade_in_samples(*fade_in_samples);
            new.set_fade_out_samples(*fade_out_samples);
            new.set_version(bumped(old.version()));
            Ok((
                vec![Primitive::UpsertRegion(new)],
                vec![Primitive::UpsertRegion(old)],
            ))
        }
        Command::RenameRegion { id, name } => {
            let old = doc
                .region(*id)
                .ok_or(CoreError::RegionNotFound(*id))?
                .clone();
            let mut new = old.clone();
            new.set_name(name.clone());
            new.set_version(bumped(old.version()));
            Ok((
                vec![Primitive::UpsertRegion(new)],
                vec![Primitive::UpsertRegion(old)],
            ))
        }
        Command::AddNote(note) => {
            if doc.note(note.id()).is_some() {
                return Err(CoreError::DuplicateId(format!(
                    "note {} already exists",
                    note.id().as_u64()
                )));
            }
            let clip = doc
                .clip(note.clip_id())
                .ok_or(CoreError::ClipNotFound(note.clip_id()))?;
            if clip.kind() != ClipKind::Midi {
                return Err(CoreError::InvalidNote(format!(
                    "clip {} is not a MIDI clip; notes cannot be added",
                    note.clip_id().as_u64()
                )));
            }
            validate_note_params(note.length_ticks(), note.pitch(), note.velocity())?;
            let mut n = note.clone();
            n.set_version(1);
            Ok((
                vec![Primitive::UpsertNote(n)],
                vec![Primitive::DeleteNote(note.id())],
            ))
        }
        Command::RemoveNote(id) => {
            let old = doc.note(*id).ok_or(CoreError::NoteNotFound(*id))?.clone();
            Ok((
                vec![Primitive::DeleteNote(*id)],
                vec![Primitive::UpsertNote(old)],
            ))
        }
        Command::UpdateNote {
            id,
            start_tick,
            length_ticks,
            pitch,
            velocity,
        } => {
            let old = doc.note(*id).ok_or(CoreError::NoteNotFound(*id))?.clone();
            validate_note_params(*length_ticks, *pitch, *velocity)?;
            let mut new = old.clone();
            new.set_start_tick(*start_tick);
            new.set_length_ticks(*length_ticks);
            new.set_pitch(*pitch);
            new.set_velocity(*velocity);
            new.set_version(bumped(old.version()));
            Ok((
                vec![Primitive::UpsertNote(new)],
                vec![Primitive::UpsertNote(old)],
            ))
        }
        Command::AddMarker(marker) => {
            if doc.marker(marker.id()).is_some() {
                return Err(CoreError::DuplicateId(format!(
                    "marker {} already exists",
                    marker.id().as_u64()
                )));
            }
            let mut m = marker.clone();
            m.set_version(1);
            Ok((
                vec![Primitive::UpsertMarker(m)],
                vec![Primitive::DeleteMarker(marker.id())],
            ))
        }
        Command::RemoveMarker(id) => {
            let old = doc
                .marker(*id)
                .ok_or(CoreError::MarkerNotFound(*id))?
                .clone();
            Ok((
                vec![Primitive::DeleteMarker(*id)],
                vec![Primitive::UpsertMarker(old)],
            ))
        }
        Command::UpdateMarker { id, name, tick } => {
            let old = doc
                .marker(*id)
                .ok_or(CoreError::MarkerNotFound(*id))?
                .clone();
            let mut new = old.clone();
            new.set_name(name.clone());
            new.set_tick(*tick);
            new.set_version(bumped(old.version()));
            Ok((
                vec![Primitive::UpsertMarker(new)],
                vec![Primitive::UpsertMarker(old)],
            ))
        }
        Command::AddAutomationLane(lane) => {
            if doc.lane(lane.id()).is_some() {
                return Err(CoreError::DuplicateId(format!(
                    "automation lane {} already exists",
                    lane.id().as_u64()
                )));
            }
            if doc.track(lane.track_id()).is_none() {
                return Err(CoreError::TrackNotFound(lane.track_id()));
            }
            if lane.parameter().is_empty() {
                return Err(CoreError::InvalidAutomation(
                    "parameter must not be empty".into(),
                ));
            }
            let mut l = lane.clone();
            l.set_version(1);
            for p in l.points_mut().iter_mut() {
                p.set_version(1);
            }
            l.sort_points()?;
            Ok((
                vec![Primitive::UpsertLane(l)],
                vec![Primitive::DeleteLane(lane.id())],
            ))
        }
        Command::RemoveAutomationLane(id) => {
            let old = doc
                .lane(*id)
                .ok_or(CoreError::AutomationLaneNotFound(*id))?
                .clone();
            Ok((
                vec![Primitive::DeleteLane(*id)],
                vec![Primitive::UpsertLane(old)],
            ))
        }
        Command::AddAutomationPoint { lane_id, point } => {
            let old = doc
                .lane(*lane_id)
                .ok_or(CoreError::AutomationLaneNotFound(*lane_id))?
                .clone();
            if old.point(point.id()).is_some() {
                return Err(CoreError::DuplicateId(format!(
                    "automation point {} already exists in lane {}",
                    point.id().as_u64(),
                    lane_id.as_u64()
                )));
            }
            validate_automation_value(point.value())?;
            let mut new = old.clone();
            let mut p = point.clone();
            p.set_version(1);
            new.points_mut().push(p);
            new.sort_points()?;
            new.set_version(bumped(old.version()));
            Ok((
                vec![Primitive::UpsertLane(new)],
                vec![Primitive::UpsertLane(old)],
            ))
        }
        Command::RemoveAutomationPoint { lane_id, point_id } => {
            let old = doc
                .lane(*lane_id)
                .ok_or(CoreError::AutomationLaneNotFound(*lane_id))?
                .clone();
            if old.point(*point_id).is_none() {
                return Err(CoreError::AutomationPointNotFound(*point_id));
            }
            let mut new = old.clone();
            new.points_mut().retain(|p| p.id() != *point_id);
            new.set_version(bumped(old.version()));
            Ok((
                vec![Primitive::UpsertLane(new)],
                vec![Primitive::UpsertLane(old)],
            ))
        }
        Command::UpdateAutomationPoint {
            lane_id,
            point_id,
            tick,
            value,
        } => {
            let old = doc
                .lane(*lane_id)
                .ok_or(CoreError::AutomationLaneNotFound(*lane_id))?
                .clone();
            validate_automation_value(*value)?;
            if old.point(*point_id).is_none() {
                return Err(CoreError::AutomationPointNotFound(*point_id));
            }
            let mut new = old.clone();
            {
                let p = new
                    .points_mut()
                    .iter_mut()
                    .find(|p| p.id() == *point_id)
                    .expect("existence checked above");
                p.set_tick(*tick);
                p.set_value(*value);
                p.set_version(bumped(p.version()));
            }
            new.sort_points()?;
            new.set_version(bumped(old.version()));
            Ok((
                vec![Primitive::UpsertLane(new)],
                vec![Primitive::UpsertLane(old)],
            ))
        }
        Command::UpsertTempoEvent { tick, bpm } => {
            let old_map = doc.tempo_map().clone();
            let mut new_map = old_map.clone();
            new_map.upsert_event(*tick, *bpm)?;
            Ok((
                vec![Primitive::SetTempoMap(new_map)],
                vec![Primitive::SetTempoMap(old_map)],
            ))
        }
        Command::RemoveTempoEvent { tick } => {
            let old_map = doc.tempo_map().clone();
            let mut new_map = old_map.clone();
            new_map.remove_event(*tick)?;
            Ok((
                vec![Primitive::SetTempoMap(new_map)],
                vec![Primitive::SetTempoMap(old_map)],
            ))
        }
    }
}

#[derive(Debug)]
struct HistoryEntry {
    label: String,
    forward: Vec<Primitive>,
    inverse: Vec<Primitive>,
}

/// Undo/Redo 履歴。メディア取り込みは履歴に積まれない（原本は不変・append-only）。
#[derive(Debug)]
pub struct History {
    undo_stack: Vec<HistoryEntry>,
    redo_stack: Vec<HistoryEntry>,
    /// 0 = 無制限。それ以外は上限件数（古いものから破棄）。
    capacity: usize,
}

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}

impl History {
    /// 無制限の履歴を作る。
    pub fn new() -> Self {
        History {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            capacity: 0,
        }
    }

    /// 上限件数つき履歴を作る。`capacity == 0` は無制限。
    pub fn with_capacity(capacity: usize) -> Self {
        History {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            capacity,
        }
    }

    /// 上限件数（0 = 無制限）。
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Undo 可能な件数。
    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    /// Redo 可能な件数。
    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    /// Undo できるか。
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Redo できるか。
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// 次に Undo されるコマンドのラベル。
    pub fn peek_undo_label(&self) -> Option<&str> {
        self.undo_stack.last().map(|e| e.label.as_str())
    }

    /// 次に Redo されるコマンドのラベル。
    pub fn peek_redo_label(&self) -> Option<&str> {
        self.redo_stack.last().map(|e| e.label.as_str())
    }

    /// 履歴をすべて破棄する（ドキュメント自体は変更しない）。
    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    /// コマンドを検証・適用し、履歴に積む。検証に失敗すれば何も変更されない。
    /// 成功時は Redo 履歴が破棄され、ドキュメント・リビジョンが 1 進む。
    pub fn execute(&mut self, doc: &mut Document, cmd: Command) -> Result<()> {
        let label = cmd.label();
        let (forward, inverse) = plan(doc, &cmd)?;
        for p in &forward {
            apply_primitive(doc, p);
        }
        doc.bump_revision();
        self.undo_stack.push(HistoryEntry {
            label,
            forward,
            inverse,
        });
        self.redo_stack.clear();
        if self.capacity > 0 {
            while self.undo_stack.len() > self.capacity {
                self.undo_stack.remove(0);
            }
        }
        Ok(())
    }

    /// 直前のコマンドを取り消す。適用したラベルを返す。空なら `NothingToUndo`。
    pub fn undo(&mut self, doc: &mut Document) -> Result<String> {
        let entry = self.undo_stack.pop().ok_or(CoreError::NothingToUndo)?;
        for p in &entry.inverse {
            apply_primitive(doc, p);
        }
        doc.bump_revision();
        let label = entry.label.clone();
        self.redo_stack.push(entry);
        Ok(label)
    }

    /// 取り消したコマンドを再適用する。空なら `NothingToRedo`。
    pub fn redo(&mut self, doc: &mut Document) -> Result<String> {
        let entry = self.redo_stack.pop().ok_or(CoreError::NothingToRedo)?;
        for p in &entry.forward {
            apply_primitive(doc, p);
        }
        doc.bump_revision();
        let label = entry.label.clone();
        self.undo_stack.push(entry);
        Ok(label)
    }
}

/// ドキュメント＋履歴の簡易エディタ（アプリ層からの利用を想定）。
#[derive(Debug)]
pub struct Editor {
    document: Document,
    history: History,
}

impl Editor {
    /// 新規エディタを作る。
    pub fn new(document: Document) -> Self {
        Editor {
            document,
            history: History::new(),
        }
    }

    /// 上限件数つき履歴で新規エディタを作る。
    pub fn with_capacity(document: Document, capacity: usize) -> Self {
        Editor {
            document,
            history: History::with_capacity(capacity),
        }
    }

    /// ドキュメント参照。
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// ドキュメント可変参照（メディア取り込み等の非アンドゥ操作用。エンティティの
    /// フィールド自体はプライベートのため、通常編集の迂回にはならない）。
    pub fn document_mut(&mut self) -> &mut Document {
        &mut self.document
    }

    /// 履歴参照。
    pub fn history(&self) -> &History {
        &self.history
    }

    /// ドキュメントを丸ごと差し替える（プロジェクト読込専用。履歴は空に戻る）。
    /// 呼び出し側は事前に参照整合性・ハッシュ検証を通したドキュメントを渡すこと。
    pub fn load_document(&mut self, document: Document) {
        let capacity = self.history.capacity();
        self.document = document;
        self.history = History::with_capacity(capacity);
    }

    /// コマンドを実行する。
    pub fn execute(&mut self, cmd: Command) -> Result<()> {
        self.history.execute(&mut self.document, cmd)
    }

    /// Undo する（ラベルを返す）。
    pub fn undo(&mut self) -> Result<String> {
        self.history.undo(&mut self.document)
    }

    /// Redo する（ラベルを返す）。
    pub fn redo(&mut self) -> Result<String> {
        self.history.redo(&mut self.document)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::MediaStore;
    use crate::model::*;
    use crate::time::SampleRate;

    fn editor() -> Editor {
        let doc = Document::with_tempo(
            "test",
            SampleRate::new(48_000).unwrap(),
            MicroBpm::from_bpm_f64(120.0).unwrap(),
        );
        Editor::new(doc)
    }

    #[test]
    fn add_update_undo_redo_track() {
        let mut ed = editor();
        let tid = ed.document().alloc_track_id();
        assert!(ed.execute(Command::AddTrack(Track::new(tid, "A"))).is_ok());
        assert_eq!(ed.document().track(tid).unwrap().version(), 1);
        assert_eq!(ed.document().revision(), 1);
        ed.execute(Command::UpdateTrack {
            id: tid,
            name: "B".into(),
            muted: true,
            solo: false,
        })
        .unwrap();
        let t = ed.document().track(tid).unwrap();
        assert_eq!((t.name(), t.muted(), t.version()), ("B", true, 2));
        assert_eq!(ed.document().revision(), 2);
        assert_eq!(ed.undo().unwrap(), format!("update track {}", tid.as_u64()));
        let t = ed.document().track(tid).unwrap();
        assert_eq!((t.name(), t.muted(), t.version()), ("A", false, 1));
        assert_eq!(ed.document().revision(), 3);
        ed.undo().unwrap();
        assert!(ed.document().track(tid).is_none());
        assert!(ed.undo().is_err());
        ed.redo().unwrap();
        ed.redo().unwrap();
        let t = ed.document().track(tid).unwrap();
        assert_eq!((t.name(), t.muted(), t.version()), ("B", true, 2));
        assert!(ed.redo().is_err());
    }

    #[test]
    fn invalid_command_changes_nothing() {
        let mut ed = editor();
        let tid = ed.document().alloc_track_id();
        ed.execute(Command::AddTrack(Track::new(tid, "A"))).unwrap();
        let rev = ed.document().revision();
        // 重複 ID
        assert!(matches!(
            ed.execute(Command::AddTrack(Track::new(tid, "dup"))),
            Err(CoreError::DuplicateId(_))
        ));
        // 存在しないリージョンへの更新
        assert!(matches!(
            ed.execute(Command::RemoveRegion(RegionId(99))),
            Err(CoreError::RegionNotFound(_))
        ));
        assert_eq!(ed.document().revision(), rev);
        assert_eq!(ed.document().track_count(), 1);
        assert!(!ed.history().can_redo());
    }

    #[test]
    fn cascade_remove_track_and_clip_undo() {
        let mut ed = editor();
        let media = ed
            .document_mut()
            .import_media("a.wav", b"data".into(), Some(48_000), 2, None)
            .unwrap();
        let tid = ed.document().alloc_track_id();
        let cid = ed.document().alloc_clip_id();
        ed.execute(Command::AddTrack(Track::new(tid, "T"))).unwrap();
        ed.execute(Command::AddClip(Clip::audio(cid, "C", media)))
            .unwrap();
        let rid = ed.document().alloc_region_id();
        let region = Region::new(
            rid,
            tid,
            cid,
            "R",
            SamplePos(0),
            SamplePos(0),
            48_000,
            100,
            100,
        )
        .unwrap();
        ed.execute(Command::AddRegion(region)).unwrap();
        let lid = ed.document().alloc_lane_id();
        ed.execute(Command::AddAutomationLane(
            AutomationLane::new(lid, tid, "gain", vec![]).unwrap(),
        ))
        .unwrap();

        // トラック削除でリージョンとレーンも消える。
        ed.execute(Command::RemoveTrack(tid)).unwrap();
        assert_eq!(ed.document().region_count(), 0);
        assert_eq!(ed.document().lane_count(), 0);
        assert_eq!(ed.document().clip_count(), 1);
        // Undo で全部戻る。
        ed.undo().unwrap();
        assert_eq!(ed.document().track_count(), 1);
        assert_eq!(ed.document().region_count(), 1);
        assert_eq!(ed.document().lane_count(), 1);
        ed.redo().unwrap();
        assert_eq!(ed.document().track_count(), 0);

        // クリップ削除の級聯（リージョン側）も Undo 可能。
        ed.undo().unwrap(); // track 復元
        ed.execute(Command::RemoveClip(cid)).unwrap();
        assert_eq!(ed.document().clip_count(), 0);
        assert_eq!(ed.document().region_count(), 0);
        ed.undo().unwrap();
        assert_eq!(ed.document().clip_count(), 1);
        assert_eq!(ed.document().region_count(), 1);
        // メディア原本は無傷。
        ed.document().media_store().verify(media).unwrap();
        let _ = MediaStore::new();
    }

    #[test]
    fn notes_require_midi_clip_and_roundtrip() {
        let mut ed = editor();
        let media = ed
            .document_mut()
            .import_media("a.wav", b"x".into(), None, 0, None)
            .unwrap();
        let audio = ed.document().alloc_clip_id();
        let midi = ed.document().alloc_clip_id();
        ed.execute(Command::AddClip(Clip::audio(audio, "A", media)))
            .unwrap();
        ed.execute(Command::AddClip(Clip::midi(midi, "M"))).unwrap();
        let bad = ed.document().alloc_note_id();
        assert!(
            ed.execute(Command::AddNote(
                Note::new(bad, audio, TickPos(0), 480, 60, 100).unwrap()
            ))
            .is_err()
        );
        let nid = ed.document().alloc_note_id();
        ed.execute(Command::AddNote(
            Note::new(nid, midi, TickPos(0), 480, 60, 100).unwrap(),
        ))
        .unwrap();
        ed.execute(Command::UpdateNote {
            id: nid,
            start_tick: TickPos(960),
            length_ticks: 240,
            pitch: 62,
            velocity: 90,
        })
        .unwrap();
        let n = ed.document().note(nid).unwrap();
        assert_eq!(
            (
                n.start_tick(),
                n.length_ticks(),
                n.pitch(),
                n.velocity(),
                n.version()
            ),
            (TickPos(960), 240, 62, 90, 2)
        );
        ed.undo().unwrap();
        assert_eq!(ed.document().note(nid).unwrap().pitch(), 60);
        // MIDI クリップ削除でノートも消え、Undo で戻る。
        ed.execute(Command::RemoveClip(midi)).unwrap();
        assert_eq!(ed.document().note_count(), 0);
        ed.undo().unwrap();
        assert_eq!(ed.document().note_count(), 1);
    }

    #[test]
    fn automation_points_and_tempo_commands() {
        let mut ed = editor();
        let tid = ed.document().alloc_track_id();
        ed.execute(Command::AddTrack(Track::new(tid, "T"))).unwrap();
        let lid = ed.document().alloc_lane_id();
        ed.execute(Command::AddAutomationLane(
            AutomationLane::new(lid, tid, "pan", vec![]).unwrap(),
        ))
        .unwrap();
        let pid = ed.document().alloc_point_id();
        ed.execute(Command::AddAutomationPoint {
            lane_id: lid,
            point: AutomationPoint::new(pid, TickPos(0), 0.0).unwrap(),
        })
        .unwrap();
        ed.execute(Command::UpdateAutomationPoint {
            lane_id: lid,
            point_id: pid,
            tick: TickPos(480),
            value: 0.5,
        })
        .unwrap();
        let lane = ed.document().lane(lid).unwrap();
        assert_eq!(lane.points()[0].value(), 0.5);
        assert_eq!(lane.points()[0].version(), 2);
        ed.undo().unwrap();
        assert_eq!(ed.document().lane(lid).unwrap().points()[0].value(), 0.0);
        assert!(
            ed.execute(Command::UpdateAutomationPoint {
                lane_id: lid,
                point_id: AutomationPointId(99),
                tick: TickPos(0),
                value: 1.0
            })
            .is_err()
        );

        ed.execute(Command::UpsertTempoEvent {
            tick: TickPos(3840),
            bpm: MicroBpm::from_bpm_f64(60.0).unwrap(),
        })
        .unwrap();
        assert_eq!(
            ed.document()
                .tempo_map()
                .bpm_at_tick(TickPos(3840))
                .as_bpm_f64(),
            60.0
        );
        ed.undo().unwrap();
        assert_eq!(ed.document().tempo_map().events().len(), 1);
        ed.redo().unwrap();
        assert_eq!(ed.document().tempo_map().events().len(), 2);
        assert!(
            ed.execute(Command::RemoveTempoEvent { tick: TickPos(0) })
                .is_err()
        );
    }

    #[test]
    fn new_command_clears_redo_and_capacity_trims() {
        let mut ed = Editor::with_capacity(
            Document::with_tempo(
                "c",
                SampleRate::new(48_000).unwrap(),
                MicroBpm::from_bpm_f64(120.0).unwrap(),
            ),
            2,
        );
        for _ in 0..3 {
            let tid = ed.document().alloc_track_id();
            ed.execute(Command::AddTrack(Track::new(tid, "t"))).unwrap();
        }
        assert_eq!(ed.history().undo_len(), 2);
        assert!(ed.undo().is_ok());
        assert!(ed.history().can_redo());
        let tid = ed.document().alloc_track_id();
        ed.execute(Command::AddTrack(Track::new(tid, "new")))
            .unwrap();
        assert!(!ed.history().can_redo());
    }

    #[test]
    fn region_references_must_exist_and_set_media_validates() {
        let mut ed = editor();
        let tid = ed.document().alloc_track_id();
        let cid = ed.document().alloc_clip_id();
        let rid = ed.document().alloc_region_id();
        let region =
            Region::new(rid, tid, cid, "r", SamplePos(0), SamplePos(0), 100, 0, 0).unwrap();
        assert!(matches!(
            ed.execute(Command::AddRegion(region.clone())),
            Err(CoreError::TrackNotFound(_))
        ));
        ed.execute(Command::AddTrack(Track::new(tid, "t"))).unwrap();
        assert!(matches!(
            ed.execute(Command::AddRegion(region)),
            Err(CoreError::ClipNotFound(_))
        ));
        // メディア未登録のオーディオクリップは追加できない。
        let orphan = MediaId::parse_hex(&"00".repeat(32)).unwrap();
        let bad_clip = ed.document().alloc_clip_id();
        assert!(matches!(
            ed.execute(Command::AddClip(Clip::audio(bad_clip, "x", orphan))),
            Err(CoreError::MediaNotFound(_))
        ));
        let _ = cid;
    }
}
