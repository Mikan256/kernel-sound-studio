//! マルチトラック・ミキサー用コアモデル／コマンドの統合テスト。

use kss_core::project::{document_from_json_str, document_to_json_string};
use kss_core::{Clip, Command, Document, Editor, MicroBpm, Region, SamplePos, SampleRate, Track};
use serde_json::Value;

fn editor() -> Editor {
    let doc = Document::with_tempo(
        "timeline",
        SampleRate::new(48_000).unwrap(),
        MicroBpm::from_bpm_f64(120.0).unwrap(),
    );
    Editor::new(doc)
}

#[test]
fn track_mix_and_master_are_undoable_and_validated() {
    let mut ed = editor();
    let tid = ed.document().alloc_track_id();
    ed.execute(Command::AddTrack(Track::new(tid, "A"))).unwrap();
    assert_eq!(
        (
            ed.document().track(tid).unwrap().gain_db(),
            ed.document().track(tid).unwrap().pan()
        ),
        (0.0, 0.0)
    );
    ed.execute(Command::SetTrackMix {
        id: tid,
        gain_db: -6.0,
        pan: -0.5,
    })
    .unwrap();
    assert_eq!(
        (
            ed.document().track(tid).unwrap().gain_db(),
            ed.document().track(tid).unwrap().pan()
        ),
        (-6.0, -0.5)
    );
    ed.execute(Command::SetMasterGain { gain_db: 3.0 }).unwrap();
    assert_eq!(ed.document().master_gain_db(), 3.0);

    ed.undo().unwrap();
    assert_eq!(ed.document().master_gain_db(), 0.0);
    ed.undo().unwrap();
    assert_eq!(
        (
            ed.document().track(tid).unwrap().gain_db(),
            ed.document().track(tid).unwrap().pan()
        ),
        (0.0, 0.0)
    );
    ed.redo().unwrap();
    ed.redo().unwrap();
    assert_eq!(ed.document().master_gain_db(), 3.0);
    assert_eq!(ed.document().track(tid).unwrap().gain_db(), -6.0);

    let rev = ed.document().revision();
    assert!(
        ed.execute(Command::SetTrackMix {
            id: tid,
            gain_db: f64::NAN,
            pan: 0.0,
        })
        .is_err()
    );
    assert!(
        ed.execute(Command::SetTrackMix {
            id: tid,
            gain_db: 0.0,
            pan: 2.0,
        })
        .is_err()
    );
    assert!(
        ed.execute(Command::SetMasterGain { gain_db: 100.0 })
            .is_err()
    );
    assert_eq!(ed.document().revision(), rev);
}

#[test]
fn region_move_and_split_are_undoable() {
    let mut ed = editor();
    let media = ed
        .document_mut()
        .import_media("a.wav", vec![1, 2, 3], Some(48_000), 1, Some(10_000))
        .unwrap();
    let t1 = ed.document().alloc_track_id();
    let t2 = ed.document().alloc_track_id();
    let cid = ed.document().alloc_clip_id();
    let rid = ed.document().alloc_region_id();
    ed.execute(Command::AddTrack(Track::new(t1, "A"))).unwrap();
    ed.execute(Command::AddTrack(Track::new(t2, "B"))).unwrap();
    ed.execute(Command::AddClip(Clip::audio(cid, "a", media)))
        .unwrap();
    ed.execute(Command::AddRegion(
        Region::new(
            rid,
            t1,
            cid,
            "r",
            SamplePos(100),
            SamplePos(10),
            1000,
            100,
            100,
        )
        .unwrap(),
    ))
    .unwrap();

    // 別トラック＋別開始位置へ移動。
    ed.execute(Command::MoveRegion {
        id: rid,
        track_id: t2,
        start_sample: SamplePos(500),
    })
    .unwrap();
    let moved = ed.document().region(rid).unwrap();
    assert_eq!(moved.track_id(), t2);
    assert_eq!(moved.start_sample(), SamplePos(500));
    assert_eq!(moved.offset_samples(), SamplePos(10));
    assert_eq!(moved.length_samples(), 1000);
    ed.undo().unwrap();
    assert_eq!(ed.document().region(rid).unwrap().track_id(), t1);
    assert_eq!(
        ed.document().region(rid).unwrap().start_sample(),
        SamplePos(100)
    );
    ed.redo().unwrap();
    assert_eq!(ed.document().region(rid).unwrap().track_id(), t2);

    // 分割: 元が左側、新 ID が右側。
    let new_id = ed.document().alloc_region_id();
    ed.execute(Command::SplitRegion {
        id: rid,
        new_region_id: new_id,
        at_sample: SamplePos(800),
    })
    .unwrap();
    let left = ed.document().region(rid).unwrap();
    let right = ed.document().region(new_id).unwrap();
    assert_eq!(
        (left.start_sample(), left.length_samples()),
        (SamplePos(500), 300)
    );
    assert_eq!(left.offset_samples(), SamplePos(10));
    assert_eq!(
        (right.start_sample(), right.length_samples()),
        (SamplePos(800), 700)
    );
    assert_eq!(right.offset_samples(), SamplePos(310));
    assert_eq!(right.track_id(), t2);
    assert_eq!(left.fade_out_samples(), 100);
    assert_eq!(right.fade_out_samples(), 100);

    ed.undo().unwrap();
    assert!(ed.document().region(new_id).is_none());
    assert_eq!(ed.document().region(rid).unwrap().length_samples(), 1000);
    ed.redo().unwrap();
    assert!(ed.document().region(new_id).is_some());

    // 不正な分割点は何も変えない。
    let rev = ed.document().revision();
    let bad_id = ed.document().alloc_region_id();
    assert!(
        ed.execute(Command::SplitRegion {
            id: rid,
            new_region_id: bad_id,
            at_sample: SamplePos(500),
        })
        .is_err()
    );
    assert_eq!(ed.document().revision(), rev);
    assert!(ed.document().region(bad_id).is_none());
}

#[test]
fn project_json_preserves_track_mix_master_and_accepts_legacy_defaults() {
    let mut ed = editor();
    let media = ed
        .document_mut()
        .import_media("a.wav", vec![9, 8, 7], Some(48_000), 1, Some(100))
        .unwrap();
    let tid = ed.document().alloc_track_id();
    ed.execute(Command::AddTrack(Track::new(tid, "Mix")))
        .unwrap();
    ed.execute(Command::SetTrackMix {
        id: tid,
        gain_db: -12.0,
        pan: 0.75,
    })
    .unwrap();
    ed.execute(Command::SetMasterGain { gain_db: -3.0 })
        .unwrap();
    let cid = ed.document().alloc_clip_id();
    ed.execute(Command::AddClip(Clip::audio(cid, "C", media)))
        .unwrap();
    let rid = ed.document().alloc_region_id();
    ed.execute(Command::AddRegion(
        Region::new(rid, tid, cid, "R", SamplePos(0), SamplePos(0), 100, 0, 0).unwrap(),
    ))
    .unwrap();

    let text = document_to_json_string(ed.document()).unwrap();
    let loaded = document_from_json_str(&text).unwrap();
    let t = loaded.track(tid).unwrap();
    assert_eq!((t.gain_db(), t.pan()), (-12.0, 0.75));
    assert_eq!(loaded.master_gain_db(), -3.0);

    // 旧形式（gain_db / pan / master が無い）は既定値で読める。
    let mut legacy: Value = serde_json::from_str(&text).unwrap();
    legacy["tracks"][0]
        .as_object_mut()
        .unwrap()
        .remove("gain_db");
    legacy["tracks"][0].as_object_mut().unwrap().remove("pan");
    legacy.as_object_mut().unwrap().remove("master");
    let loaded_legacy = document_from_json_str(&legacy.to_string()).unwrap();
    let t = loaded_legacy.track(tid).unwrap();
    assert_eq!((t.gain_db(), t.pan()), (0.0, 0.0));
    assert_eq!(loaded_legacy.master_gain_db(), 0.0);

    // 範囲外は拒否。
    let mut bad = serde_json::from_str::<Value>(&text).unwrap();
    bad["tracks"][0]["pan"] = serde_json::json!(5.0);
    assert!(document_from_json_str(&bad.to_string()).is_err());
    let mut bad = serde_json::from_str::<Value>(&text).unwrap();
    bad["master"]["gain_db"] = serde_json::json!(1000.0);
    assert!(document_from_json_str(&bad.to_string()).is_err());
    let _ = Document::new("x", ed.document().tempo_map().clone());
}
