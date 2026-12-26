//! プロジェクト JSON（kss-core）往復と参照整合性検証の統合テスト。

use kss_core::media::MediaId;
use kss_core::model::{
    AutomationLane, AutomationPoint, Clip, Document, Marker, Note, Region, Track,
};
use kss_core::project::{
    document_from_json, document_from_json_str, document_to_json, document_to_json_string,
};
use kss_core::time::{MicroBpm, SamplePos, SampleRate, TickPos};
use kss_core::{Command, CoreError, Editor};
use serde_json::Value;

fn bpm(v: f64) -> MicroBpm {
    MicroBpm::from_bpm_f64(v).unwrap()
}

struct Built {
    ed: Editor,
    media_bytes: Vec<u8>,
}

fn build() -> Built {
    let doc = Document::with_tempo("project-test", SampleRate::new(48_000).unwrap(), bpm(120.0));
    let mut ed = Editor::new(doc);
    let media_bytes = b"fake-wav-bytes-0123456789-abcdef".to_vec();
    let media = ed
        .document_mut()
        .import_media(
            "tone.wav",
            media_bytes.clone(),
            Some(48_000),
            2,
            Some(48_000),
        )
        .unwrap();

    let track = ed.document().alloc_track_id();
    ed.execute(Command::AddTrack(Track::new(track, "Main")))
        .unwrap();
    ed.execute(Command::UpdateTrack {
        id: track,
        name: "Main".into(),
        muted: true,
        solo: false,
    })
    .unwrap();

    let audio_clip = ed.document().alloc_clip_id();
    ed.execute(Command::AddClip(Clip::audio(audio_clip, "Tone", media)))
        .unwrap();
    let midi_clip = ed.document().alloc_clip_id();
    ed.execute(Command::AddClip(Clip::midi(midi_clip, "Keys")))
        .unwrap();

    let region = ed.document().alloc_region_id();
    ed.execute(Command::AddRegion(
        Region::new(
            region,
            track,
            audio_clip,
            "Trimmed",
            SamplePos(100),
            SamplePos(4_800),
            24_000,
            480,
            240,
        )
        .unwrap(),
    ))
    .unwrap();

    let note = ed.document().alloc_note_id();
    ed.execute(Command::AddNote(
        Note::new(note, midi_clip, TickPos(960), 480, 62, 90).unwrap(),
    ))
    .unwrap();

    let marker = ed.document().alloc_marker_id();
    ed.execute(Command::AddMarker(Marker::new(
        marker,
        "Chorus",
        TickPos(3_840),
    )))
    .unwrap();

    let lane = ed.document().alloc_lane_id();
    ed.execute(Command::AddAutomationLane(
        AutomationLane::new(lane, track, "gain_db", vec![]).unwrap(),
    ))
    .unwrap();
    let point = ed.document().alloc_point_id();
    ed.execute(Command::AddAutomationPoint {
        lane_id: lane,
        point: AutomationPoint::new(point, TickPos(0), -3.0).unwrap(),
    })
    .unwrap();
    ed.execute(Command::UpdateAutomationPoint {
        lane_id: lane,
        point_id: point,
        tick: TickPos(480),
        value: -6.0,
    })
    .unwrap();

    ed.execute(Command::UpsertTempoEvent {
        tick: TickPos(3_840),
        bpm: bpm(60.0),
    })
    .unwrap();

    Built { ed, media_bytes }
}

#[test]
fn document_project_roundtrip_preserves_semantics_and_undo_works() {
    let built = build();
    let original = built.ed.document();
    let text = document_to_json_string(original).unwrap();
    assert!(text.contains("\"kss-document\""));

    let loaded = document_from_json_str(&text).unwrap();
    assert_eq!(loaded.title(), original.title());
    assert_eq!(loaded.revision(), original.revision());
    assert_eq!(loaded.tempo_map().events(), original.tempo_map().events());
    assert_eq!(loaded.tempo_map().bpm_at_tick(TickPos(3_840)), bpm(60.0));

    // メディア: ハッシュ参照が保たれ、原本バイト列が一致する。
    assert_eq!(loaded.media_store().len(), 1);
    let media_id = loaded.media_store().ids().next().unwrap();
    assert_eq!(
        loaded.media_store().bytes(media_id).unwrap(),
        built.media_bytes.as_slice()
    );
    loaded.media_store().verify(media_id).unwrap();
    let rec = loaded.media_store().get(media_id).unwrap();
    assert_eq!(rec.original_name(), "tone.wav");
    assert_eq!(rec.sample_rate(), Some(48_000));
    assert_eq!(rec.channels(), 2);
    assert_eq!(rec.frame_count(), Some(48_000));
    assert_eq!(rec.byte_len(), built.media_bytes.len() as u64);

    // トラック（ミュート＋版）、クリップ、リージョン（トリム/フェード）、ノート、マーカー、レーン。
    let track = loaded.tracks().next().unwrap();
    assert_eq!(
        (track.name(), track.muted(), track.solo(), track.version()),
        ("Main", true, false, 2)
    );
    let clips: Vec<_> = loaded.clips().collect();
    assert_eq!(clips.len(), 2);
    assert!(
        clips
            .iter()
            .any(|c| c.kind() == kss_core::ClipKind::Audio { media_id })
    );
    assert!(clips.iter().any(|c| c.kind() == kss_core::ClipKind::Midi));

    let region = loaded.regions().next().unwrap();
    assert_eq!(region.start_sample(), SamplePos(100));
    assert_eq!(region.offset_samples(), SamplePos(4_800));
    assert_eq!(region.length_samples(), 24_000);
    assert_eq!(region.fade_in_samples(), 480);
    assert_eq!(region.fade_out_samples(), 240);

    let note = loaded.notes().next().unwrap();
    assert_eq!(
        (
            note.start_tick(),
            note.length_ticks(),
            note.pitch(),
            note.velocity()
        ),
        (TickPos(960), 480, 62, 90)
    );
    let marker = loaded.markers().next().unwrap();
    assert_eq!((marker.name(), marker.tick()), ("Chorus", TickPos(3_840)));

    let lane = loaded.lanes().next().unwrap();
    assert_eq!(lane.parameter(), "gain_db");
    assert_eq!(lane.points().len(), 1);
    assert_eq!(lane.points()[0].value(), -6.0);
    assert_eq!(lane.points()[0].version(), 2);
    assert_eq!(lane.points()[0].tick(), TickPos(480));

    // 採番が既存 ID と衝突しない。
    let max_track = loaded.tracks().map(|t| t.id().as_u64()).max().unwrap();
    assert!(loaded.alloc_track_id().as_u64() > max_track);

    // 読込後の編集＋Undo/Redo が正常に効く。
    let mut ed = Editor::new(loaded);
    assert!(!ed.history().can_undo());
    let tid = ed.document().tracks().next().unwrap().id();
    ed.execute(Command::UpdateTrack {
        id: tid,
        name: "Renamed".into(),
        muted: true,
        solo: false,
    })
    .unwrap();
    assert_eq!(ed.document().track(tid).unwrap().name(), "Renamed");
    ed.undo().unwrap();
    assert_eq!(ed.document().track(tid).unwrap().name(), "Main");
    ed.redo().unwrap();
    assert_eq!(ed.document().track(tid).unwrap().name(), "Renamed");
}

fn tampered_value(mutate: impl FnOnce(&mut Value)) -> Value {
    let built = build();
    let mut v = document_to_json(built.ed.document());
    mutate(&mut v);
    v
}

#[test]
fn tampered_media_hash_is_rejected() {
    let v = tampered_value(|v| {
        let data = v["media"][0]["data_base64"].as_str().unwrap().to_string();
        let first = data.chars().next().unwrap();
        let replacement = if first == 'A' { 'B' } else { 'A' };
        v["media"][0]["data_base64"] =
            serde_json::json!(format!("{replacement}{}", &data[first.len_utf8()..]));
    });
    let err = document_from_json(&v).unwrap_err();
    assert!(
        matches!(err, CoreError::HashMismatch { .. }),
        "expected HashMismatch, got {err:?}"
    );
}

#[test]
fn tampered_byte_len_and_missing_data_are_rejected() {
    let v = tampered_value(|v| {
        v["media"][0]["byte_len"] = serde_json::json!(999_999);
    });
    assert!(document_from_json(&v).is_err());

    let v = tampered_value(|v| {
        v["media"][0].as_object_mut().unwrap().remove("data_base64");
    });
    let err = document_from_json(&v).unwrap_err();
    assert!(err.to_string().contains("no embedded data"), "{err}");
}

#[test]
fn dangling_references_and_duplicates_are_rejected() {
    // リージョン → 存在しないトラック。
    let v = tampered_value(|v| {
        v["regions"][0]["track_id"] = serde_json::json!(999);
    });
    assert!(matches!(
        document_from_json(&v),
        Err(CoreError::TrackNotFound(_))
    ));

    // ノート → 音声クリップ（MIDI ではない）。
    let v = tampered_value(|v| {
        let audio_clip = v["clips"][0]["id"].clone();
        v["notes"][0]["clip_id"] = audio_clip;
    });
    assert!(document_from_json(&v).is_err());

    // クリップ → 存在しないメディア。
    let v = tampered_value(|v| {
        v["clips"][0]["kind"]["media_id"] = serde_json::json!("00".repeat(32));
    });
    assert!(matches!(
        document_from_json(&v),
        Err(CoreError::MediaNotFound(_))
    ));
    let _ = MediaId::parse_hex(&"00".repeat(32)).unwrap();

    // トラック ID の重複。
    let v = tampered_value(|v| {
        let dup = v["tracks"][0].clone();
        v["tracks"].as_array_mut().unwrap().push(dup);
    });
    assert!(matches!(
        document_from_json(&v),
        Err(CoreError::DuplicateId(_))
    ));
}

#[test]
fn unsupported_version_and_out_of_range_region_are_rejected() {
    let v = tampered_value(|v| {
        v["version"] = serde_json::json!(999);
    });
    let err = document_from_json(&v).unwrap_err();
    assert!(err.to_string().contains("unsupported version"), "{err}");

    // フレーム数（48_000）を超えるリージョン。
    let v = tampered_value(|v| {
        v["regions"][0]["offset_samples"] = serde_json::json!(40_000);
        v["regions"][0]["length_samples"] = serde_json::json!(20_000);
    });
    let err = document_from_json(&v).unwrap_err();
    assert!(err.to_string().contains("exceeds media frames"), "{err}");
}
