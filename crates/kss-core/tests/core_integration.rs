//! 公開 API のみを使う統合・性質テスト（kss-core T3）。

use kss_core::media::{MediaId, MediaStore};
use kss_core::model::{
    AutomationLane, AutomationPoint, Clip, Document, Marker, Note, Region, Track,
};
use kss_core::time::{MicroBpm, PPQ, SamplePos, SampleRate, TempoEvent, TempoMap, TickPos};
use kss_core::{Command, Editor};

fn bpm(v: f64) -> MicroBpm {
    MicroBpm::from_bpm_f64(v).unwrap()
}

fn editor() -> Editor {
    let doc = Document::with_tempo("integration", SampleRate::new(48_000).unwrap(), bpm(120.0));
    Editor::new(doc)
}

/// 決定的な擬似乱数（外部クレートなしで性質テストを行う）。
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 11
    }
    fn range(&mut self, lo: i64, hi: i64) -> i64 {
        lo + (self.next() % ((hi - lo) as u64)) as i64
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// ドキュメントの観察可能な状態を文字列化する（リビジョンやアロケータは除く）。
fn snapshot(ed: &Editor) -> String {
    let doc = ed.document();
    let mut s = String::new();
    for t in doc.tracks() {
        s += &format!(
            "T{}:{}/m{}/s{}/v{};",
            t.id().as_u64(),
            t.name(),
            t.muted(),
            t.solo(),
            t.version()
        );
    }
    for c in doc.clips() {
        s += &format!(
            "C{}:{}/{:?}/v{};",
            c.id().as_u64(),
            c.name(),
            c.kind(),
            c.version()
        );
    }
    for r in doc.regions() {
        s += &format!(
            "R{}:t{}c{}/{}/{}..{}/off{}/len{}/f{}..{}/v{};",
            r.id().as_u64(),
            r.track_id().as_u64(),
            r.clip_id().as_u64(),
            r.name(),
            r.start_sample().get(),
            r.end_sample().get(),
            r.offset_samples().get(),
            r.length_samples(),
            r.fade_in_samples(),
            r.fade_out_samples(),
            r.version()
        );
    }
    for n in doc.notes() {
        s += &format!(
            "N{}:c{}/{}+{}/p{}/vel{}/v{};",
            n.id().as_u64(),
            n.clip_id().as_u64(),
            n.start_tick().get(),
            n.length_ticks(),
            n.pitch(),
            n.velocity(),
            n.version()
        );
    }
    for m in doc.markers_by_tick() {
        s += &format!(
            "M{}:{}/@{}/v{};",
            m.id().as_u64(),
            m.name(),
            m.tick().get(),
            m.version()
        );
    }
    for l in doc.lanes() {
        s += &format!(
            "L{}:t{}/{}/v{}[",
            l.id().as_u64(),
            l.track_id().as_u64(),
            l.parameter(),
            l.version()
        );
        for p in l.points() {
            s += &format!(
                "{}@{}={}/v{};",
                p.id().as_u64(),
                p.tick().get(),
                p.value(),
                p.version()
            );
        }
        s += "];";
    }
    for e in doc.tempo_map().events() {
        s += &format!("E{}@{};", e.bpm.micro(), e.tick.get());
    }
    s += &format!("media:{}", doc.media_store().len());
    s
}

#[test]
fn full_workflow_media_to_undo() {
    let mut ed = editor();
    let media = ed
        .document_mut()
        .import_media(
            "take1.wav",
            b"fake-wav-bytes".to_vec(),
            Some(48_000),
            2,
            Some(48_000),
        )
        .unwrap();
    assert_eq!(
        ed.document().revision(),
        0,
        "取り込みはリビジョンを進めない"
    );

    let tid = ed.document().alloc_track_id();
    let cid = ed.document().alloc_clip_id();
    let mid = ed.document().alloc_clip_id();
    ed.execute(Command::AddTrack(Track::new(tid, "Audio 1")))
        .unwrap();
    ed.execute(Command::AddClip(Clip::audio(cid, "take1", media)))
        .unwrap();
    ed.execute(Command::AddClip(Clip::midi(mid, "keys")))
        .unwrap();
    let rid = ed.document().alloc_region_id();
    ed.execute(Command::AddRegion(
        Region::new(
            rid,
            tid,
            cid,
            "chorus",
            SamplePos(48_000),
            SamplePos(2_400),
            24_000,
            480,
            480,
        )
        .unwrap(),
    ))
    .unwrap();
    let nid = ed.document().alloc_note_id();
    ed.execute(Command::AddNote(
        Note::new(nid, mid, TickPos(0), 480, 60, 100).unwrap(),
    ))
    .unwrap();
    let mk = ed.document().alloc_marker_id();
    ed.execute(Command::AddMarker(Marker::new(mk, "A", TickPos(3840))))
        .unwrap();
    let lid = ed.document().alloc_lane_id();
    ed.execute(Command::AddAutomationLane(
        AutomationLane::new(lid, tid, "gain_db", vec![]).unwrap(),
    ))
    .unwrap();
    let pid = ed.document().alloc_point_id();
    ed.execute(Command::AddAutomationPoint {
        lane_id: lid,
        point: AutomationPoint::new(pid, TickPos(0), -6.0).unwrap(),
    })
    .unwrap();

    // マーカー（ティック 3840 = 4 拍目）は 120 BPM でサンプル 96000。
    let marker = ed.document().marker(mk).unwrap();
    assert_eq!(
        ed.document().tempo_map().ticks_to_samples(marker.tick()),
        SamplePos(96_000)
    );
    ed.document().media_store().verify_all().unwrap();
    assert_eq!(
        ed.document().media_store().bytes(media).unwrap(),
        b"fake-wav-bytes"
    );

    // テンポ変更後もマーカーのティックは不変で、サンプルだけが追従する。
    ed.execute(Command::UpsertTempoEvent {
        tick: TickPos(0),
        bpm: bpm(60.0),
    })
    .unwrap();
    assert_eq!(
        ed.document().tempo_map().ticks_to_samples(TickPos(3840)),
        SamplePos(192_000)
    );
    ed.undo().unwrap();
    assert_eq!(
        ed.document().tempo_map().ticks_to_samples(TickPos(3840)),
        SamplePos(96_000)
    );

    // 全件 Undo で初期状態に戻り、Redo で取り戻せる。
    let before_undo_all = snapshot(&ed);
    let n = ed.history().undo_len();
    for _ in 0..n {
        ed.undo().unwrap();
    }
    assert_eq!(ed.document().track_count(), 0);
    assert_eq!(ed.document().clip_count(), 0);
    assert_eq!(ed.document().region_count(), 0);
    assert_eq!(ed.document().note_count(), 0);
    assert_eq!(ed.document().marker_count(), 0);
    assert_eq!(ed.document().lane_count(), 0);
    // メディア原本は Undo でも消えない（append-only）。
    assert!(ed.document().media_store().contains(media));
    for _ in 0..n {
        ed.redo().unwrap();
    }
    assert_eq!(snapshot(&ed), before_undo_all);
}

#[test]
fn media_store_is_content_addressed_and_immutable() {
    let mut store = MediaStore::new();
    let a = store
        .import_bytes("one.wav", vec![1, 2, 3], Some(44_100), 1, None)
        .unwrap();
    let b = store
        .import_bytes("two.wav", vec![1, 2, 3], Some(48_000), 2, None)
        .unwrap();
    assert_eq!(a, b);
    assert_eq!(store.len(), 1);
    assert_eq!(MediaId::parse_hex(&a.to_hex()).unwrap(), a, "hex roundtrip");
    // 部分読み取りは原本を変えない。
    assert_eq!(store.read_range(a, 1..2).unwrap(), [2]);
    store.verify(a).unwrap();
    assert!(store.read_range(a, 2..9).is_err());
    assert!(
        store
            .bytes(MediaId::parse_hex(&"ff".repeat(32)).unwrap())
            .is_none()
    );
}

#[test]
fn time_model_property_random_tempo_maps() {
    let mut rng = Lcg(0xdead_beef);
    for _case in 0..40 {
        let sr_hz = [44_100u32, 48_000, 96_000][(rng.below(3)) as usize];
        let mut events = vec![TempoEvent {
            tick: TickPos(0),
            bpm: bpm(120.0),
        }];
        for _ in 0..rng.below(4) {
            let tick = TickPos(rng.range(1, 40) * PPQ);
            events.push(TempoEvent {
                tick,
                bpm: MicroBpm::new(rng.range(40_000_000, 240_000_000)).unwrap(),
            });
        }
        let map = TempoMap::from_events(SampleRate::new(sr_hz).unwrap(), events).unwrap();
        // 単調性と往復（1 ティック以内）。
        let mut prev = i64::MIN;
        let mut t = -PPQ;
        while t <= 60 * PPQ {
            let s = map.ticks_to_samples(TickPos(t));
            assert!(s.get() >= prev, "non-monotonic at tick {t}");
            prev = s.get();
            let back = map.samples_to_ticks(s);
            assert!(
                (back.get() - t).abs() <= 1,
                "tick {t} -> {} -> {}",
                s.get(),
                back.get()
            );
            t += 37;
        }
    }
}

#[test]
fn property_random_command_sequence_undo_redo() {
    let mut ed = editor();
    let mut rng = Lcg(0x0123_4567_89ab_cdef);
    // ランダムだが決定的に、常に有効なコマンド列を組む（Add 中心 + Update/Move）。
    let mut track_ids = Vec::new();
    let mut clip_ids = Vec::new();
    let executable = 120;
    for step in 0..executable {
        match rng.below(6) {
            0 => {
                let tid = ed.document().alloc_track_id();
                ed.execute(Command::AddTrack(Track::new(tid, format!("track-{step}"))))
                    .unwrap_or_else(|_| panic!("add track"));
                track_ids.push(tid);
            }
            1 => {
                let cid = ed.document().alloc_clip_id();
                let kind_rng = rng.below(2);
                if kind_rng == 0 {
                    let media = ed
                        .document_mut()
                        .import_media("m.bin", vec![rng.below(256) as u8; 16], None, 0, None)
                        .unwrap();
                    ed.execute(Command::AddClip(Clip::audio(cid, "a", media)))
                        .unwrap();
                } else {
                    ed.execute(Command::AddClip(Clip::midi(cid, "m"))).unwrap();
                }
                clip_ids.push(cid);
            }
            2 if !track_ids.is_empty() && !clip_ids.is_empty() => {
                let tid = track_ids[(rng.below(track_ids.len() as u64)) as usize];
                let cid = clip_ids[(rng.below(clip_ids.len() as u64)) as usize];
                let rid = ed.document().alloc_region_id();
                let start = rng.range(0, 200_000);
                let region = Region::new(
                    rid,
                    tid,
                    cid,
                    "r",
                    SamplePos(start),
                    SamplePos(0),
                    rng.range(1, 48_000) as u64,
                    0,
                    0,
                )
                .unwrap();
                ed.execute(Command::AddRegion(region)).unwrap();
            }
            3 => {
                let mk = ed.document().alloc_marker_id();
                let tick = TickPos(rng.range(0, 40_000));
                ed.execute(Command::AddMarker(Marker::new(mk, "mk", tick)))
                    .unwrap();
            }
            4 if !track_ids.is_empty() => {
                let tid = track_ids[(rng.below(track_ids.len() as u64)) as usize];
                let lid = ed.document().alloc_lane_id();
                if ed
                    .execute(Command::AddAutomationLane(
                        AutomationLane::new(lid, tid, "pan", vec![]).unwrap(),
                    ))
                    .is_ok()
                {
                    let pid = ed.document().alloc_point_id();
                    let tick = TickPos(rng.range(0, 20_000));
                    ed.execute(Command::AddAutomationPoint {
                        lane_id: lid,
                        point: AutomationPoint::new(
                            pid,
                            tick,
                            (rng.below(200) as f64 - 100.0) / 100.0,
                        )
                        .unwrap(),
                    })
                    .unwrap();
                }
            }
            _ => {
                let tick = TickPos(rng.range(0, 40_000));
                let bpm = MicroBpm::new(rng.range(60_000_000, 180_000_000)).unwrap();
                ed.execute(Command::UpsertTempoEvent { tick, bpm }).unwrap();
            }
        }
    }
    let final_snapshot = snapshot(&ed);
    let n = ed.history().undo_len();
    // レーン追加アームはポイント追加を併せて実行するため、件数はステップ数以上になる。
    assert!(n >= executable, "undo_len {n} < steps {executable}");
    // 全部 Undo すると初期状態（メディアは残る）に戻る。
    for _ in 0..n {
        ed.undo().unwrap();
    }
    assert_eq!(ed.document().track_count(), 0);
    assert_eq!(ed.document().clip_count(), 0);
    assert_eq!(ed.document().region_count(), 0);
    assert_eq!(ed.document().marker_count(), 0);
    assert_eq!(ed.document().lane_count(), 0);
    assert_eq!(
        ed.document().tempo_map().events(),
        vec![TempoEvent {
            tick: TickPos(0),
            bpm: bpm(120.0)
        }]
    );
    // 全部 Redo すると最終状態に正確に戻る（エンティティ版含む）。
    for _ in 0..n {
        ed.redo().unwrap();
    }
    assert_eq!(snapshot(&ed), final_snapshot);
    ed.document().media_store().verify_all().unwrap();
}

#[test]
fn deterministic_rounding_cases() {
    // 48kHz / 6000BPM: 1 ティック = 0.5 サンプル。ties-to-even。
    let map = TempoMap::new(SampleRate::new(48_000).unwrap(), bpm(6000.0));
    let got: Vec<i64> = (0..=8)
        .map(|t| map.ticks_to_samples(TickPos(t)).get())
        .collect();
    assert_eq!(got, vec![0, 0, 1, 2, 2, 2, 3, 4, 4]);
    // 同値で繰り返しても同じ結果（決定論性）。
    for t in 0..100 {
        assert_eq!(
            map.ticks_to_samples(TickPos(t)),
            map.ticks_to_samples(TickPos(t))
        );
    }
}
