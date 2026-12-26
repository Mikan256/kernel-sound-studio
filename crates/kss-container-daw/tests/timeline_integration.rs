//! DAW マルチトラック・タイムライン＋ミキサーの統合テスト。

use std::path::PathBuf;

use kss_container_daw::{DawState, PluginHost, layout_timeline};
use kss_core::SamplePos;
use kss_engine::{AudioBuffer, decode_wav, encode_wav_pcm16};

fn constant_wav(sample_rate: u32, channels: u16, frames: usize, value: f32) -> Vec<u8> {
    let mut buf = AudioBuffer::new(sample_rate, channels, frames).unwrap();
    buf.samples_mut().fill(value);
    encode_wav_pcm16(&buf)
}

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "kss-daw-timeline-{tag}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn two_track_mix_trim_split_move_delete_and_undo() {
    let mut daw = DawState::with_plugin_host(PluginHost::in_process());

    // トラック 1: 左に常数 0.5 の WAV を 1000..1100 へ。
    let t1 = daw.add_track("Left").unwrap();
    let r1 = daw
        .import_wav_bytes_into_track(
            t1,
            "left.wav",
            constant_wav(48_000, 1, 200, 0.5),
            None,
            SamplePos(1_000),
        )
        .unwrap();
    // トラック 2（新規）: 常数 -0.25 の WAV を 1000..1100 へ。
    let r2 = daw
        .import_wav_new_track(
            "right.wav",
            constant_wav(48_000, 1, 200, -0.25),
            SamplePos(1_000),
        )
        .unwrap();
    let t2 = daw.document().region(r2).unwrap().track_id();
    assert_ne!(t1, t2);
    assert_eq!(daw.document().track_count(), 3); // Piano Roll のトラック + 2 本
    assert_eq!(daw.timeline_tracks().len(), 3);
    assert_eq!(daw.timeline_regions().len(), 2);
    assert_eq!(daw.timeline_end_sample(), 1_200);

    // 移動: r2 を 2000 へ。
    daw.move_region(r2, t2, SamplePos(2_000)).unwrap();
    assert_eq!(
        daw.document().region(r2).unwrap().start_sample(),
        SamplePos(2_000)
    );
    daw.undo().unwrap();
    assert_eq!(
        daw.document().region(r2).unwrap().start_sample(),
        SamplePos(1_000)
    );

    // トリム: r1 をオフセット 50 / 長さ 100 へ。
    daw.trim_region(r1, 50, 100).unwrap();
    {
        let r = daw.document().region(r1).unwrap();
        assert_eq!(
            (r.offset_samples(), r.length_samples()),
            (SamplePos(50), 100)
        );
    }
    daw.undo().unwrap();
    assert_eq!(daw.document().region(r1).unwrap().length_samples(), 200);

    // 分割: r1 を 1050 で。
    let new_id = daw.split_region(r1, SamplePos(1_050)).unwrap();
    assert_eq!(daw.timeline_regions().len(), 3);
    {
        let left = daw
            .timeline_regions()
            .into_iter()
            .find(|r| r.id == r1)
            .unwrap();
        let right = daw
            .timeline_regions()
            .into_iter()
            .find(|r| r.id == new_id)
            .unwrap();
        assert_eq!((left.start_sample, left.length_samples), (1_000, 50));
        assert_eq!((right.start_sample, right.length_samples), (1_050, 150));
    }
    daw.undo().unwrap();
    assert_eq!(daw.timeline_regions().len(), 2);
    assert_eq!(daw.document().region(r1).unwrap().length_samples(), 200);

    // ミキサー: 左を -6.0206dB（約0.5倍）＋左パン、右は右パン、マスター -6.0206dB。
    daw.set_track_mix(t1, -6.020_599_913_279_624, -1.0).unwrap();
    let t2id = t2;
    daw.set_track_mix(t2id, 0.0, 1.0).unwrap();
    daw.set_master_gain(-6.020_599_913_279_624).unwrap();

    let mix = daw.mix_buffer().unwrap();
    assert_eq!(mix.channels(), 2);
    assert!(mix.frames() >= 1_100, "frames {}", mix.frames());
    // 1000..（両方）: 左 0.5*0.5*0.5 = 0.125、右 -0.25*1*0.5 = -0.125
    for f in [1_000usize, 1_050, 1_100] {
        assert!(
            (mix.sample(f, 0) - 0.125).abs() < 1e-5,
            "L@{f}={}",
            mix.sample(f, 0)
        );
        assert!(
            (mix.sample(f, 1) + 0.125).abs() < 1e-5,
            "R@{f}={}",
            mix.sample(f, 1)
        );
    }
    // 0..1000 は無音。
    assert!(mix.frame_range_is_silent(0..1_000));

    // ミュートで片方が無音に。
    daw.set_track_muted(t2id, true).unwrap();
    let muted = daw.mix_buffer().unwrap();
    for f in [1_000usize, 1_050] {
        assert!(
            muted.sample(f, 1).abs() < 1e-9,
            "muted R@{f}={}",
            muted.sample(f, 1)
        );
        assert!((muted.sample(f, 0) - 0.125).abs() < 1e-5);
    }
    daw.undo().unwrap();

    // ソロ: 左だけが聞こえ、右は無音になる（Undo で戻る）。スナップショットにも反映される。
    daw.set_track_solo(t1, true).unwrap();
    assert!(
        daw.timeline_tracks()
            .iter()
            .find(|t| t.id == t1)
            .unwrap()
            .solo
    );
    let soloed = daw.mix_buffer().unwrap();
    for f in [1_000usize, 1_050] {
        assert!(
            (soloed.sample(f, 0) - 0.125).abs() < 1e-5,
            "solo L@{f}={}",
            soloed.sample(f, 0)
        );
        assert!(
            soloed.sample(f, 1).abs() < 1e-9,
            "solo-excluded R@{f}={}",
            soloed.sample(f, 1)
        );
    }
    daw.undo().unwrap();
    assert!(
        !daw.timeline_tracks()
            .iter()
            .find(|t| t.id == t1)
            .unwrap()
            .solo
    );

    // WAV 書出し → 再読込で一致（量子化誤差以内）。
    let bytes = daw.mix_wav_bytes().unwrap();
    let decoded = decode_wav(&bytes).unwrap();
    assert_eq!(decoded.sample_rate(), 48_000);
    assert_eq!(decoded.channels(), 2);
    assert_eq!(decoded.frames(), mix.frames());
    for f in [0usize, 999, 1_000, 1_050, 1_199] {
        for ch in 0..2 {
            let a = mix.sample(f, ch);
            let b = decoded.sample(f, ch);
            assert!(
                (a - b).abs() < 2.0 / 32_768.0,
                "frame {f} ch {ch}: {a} vs {b}"
            );
        }
    }

    // トラック追加/名前/削除とリージョン削除は Undo 可能。
    let t3 = daw.add_track("Temp").unwrap();
    daw.rename_track(t3, "Renamed").unwrap();
    assert_eq!(daw.document().track(t3).unwrap().name(), "Renamed");
    daw.undo().unwrap();
    assert_eq!(daw.document().track(t3).unwrap().name(), "Temp");
    daw.delete_track(t3).unwrap();
    assert!(daw.document().track(t3).is_none());
    daw.undo().unwrap();
    assert!(daw.document().track(t3).is_some());

    daw.delete_region(r1).unwrap();
    assert!(daw.document().region(r1).is_none());
    daw.undo().unwrap();
    assert!(daw.document().region(r1).is_some());

    // 不正入力は状態を変えない。
    let rev = daw.document().revision();
    assert!(
        daw.import_wav_bytes_into_track(t1, "bad.wav", b"not wav".to_vec(), None, SamplePos::ZERO)
            .is_err()
    );
    assert!(
        daw.import_wav_bytes_into_track(
            t1,
            "wrong-rate.wav",
            constant_wav(44_100, 1, 10, 0.5),
            None,
            SamplePos::ZERO,
        )
        .is_err()
    );
    assert!(daw.set_track_mix(t1, f64::NAN, 0.0).is_err());
    assert_eq!(daw.document().revision(), rev);
}

#[test]
fn layout_timeline_maps_regions_to_fractions() {
    let mut daw = DawState::with_plugin_host(PluginHost::in_process());
    let t = daw.add_track("A").unwrap();
    let r = daw
        .import_wav_bytes_into_track(
            t,
            "a.wav",
            constant_wav(48_000, 1, 1_000, 0.1),
            None,
            SamplePos(500),
        )
        .unwrap();
    let rects = layout_timeline(
        &daw.timeline_tracks(),
        &daw.timeline_regions(),
        2_000,
        800.0,
    );
    let hit = rects.iter().find(|x| x.id == r).expect("region rect");
    assert_eq!(hit.track_id, t);
    assert!((hit.x - 200.0).abs() < 1e-9);
    assert!((hit.width - 400.0).abs() < 1e-9);
}

#[test]
fn export_mix_wav_file_roundtrip_via_shell_bytes() {
    let dir = temp_dir("export");
    let path = dir.join("mix.wav");
    let mut daw = DawState::with_plugin_host(PluginHost::in_process());
    let t = daw.add_track("A").unwrap();
    daw.import_wav_bytes_into_track(
        t,
        "a.wav",
        constant_wav(48_000, 2, 480, 0.25),
        None,
        SamplePos::ZERO,
    )
    .unwrap();
    let buffer = daw.export_mix_wav_file(&path).unwrap();
    assert_eq!(buffer.frames(), 480);
    let bytes = std::fs::read(&path).unwrap();
    let decoded = decode_wav(&bytes).unwrap();
    assert_eq!(decoded.frames(), 480);
    assert_eq!(decoded.sample_rate(), 48_000);
    assert!(decoded.peak() > 0.1);
    let _ = std::fs::remove_dir_all(&dir);
}
