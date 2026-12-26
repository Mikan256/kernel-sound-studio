//! kss-engine T4 統合テスト: WAV 編集、オフラインレンダ、MIDI、テンポ、トランスポート、再生経路。

use kss_core::{
    Clip, Command, Document, Editor, MicroBpm, Note, SamplePos, SampleRate, TempoEvent, TempoMap,
    TickPos, Track,
};
use kss_engine::{
    AudioBuffer, Engine, MidiEvent, MidiEventKind, Playback, ProcessParams, Transport, decode_wav,
    encode_wav_pcm16, midi_events_from_document, reference_tone, render_processed,
};

fn bpm(v: f64) -> MicroBpm {
    MicroBpm::from_bpm_f64(v).unwrap()
}

fn doc_with_tempo() -> Document {
    Document::with_tempo("engine-test", SampleRate::new(48_000).unwrap(), bpm(120.0))
}

fn constant_wav_bytes(sample_rate: u32, channels: u16, frames: usize, value: f32) -> Vec<u8> {
    let mut buf = AudioBuffer::new(sample_rate, channels, frames).unwrap();
    buf.samples_mut().fill(value);
    encode_wav_pcm16(&buf)
}

#[allow(clippy::too_many_arguments)]
fn add_audio_region(
    ed: &mut Editor,
    name: &str,
    bytes: Vec<u8>,
    start: i64,
    offset: u64,
    length: u64,
    fade_in: u64,
    fade_out: u64,
) {
    let media = ed
        .document_mut()
        .import_media(name, bytes, Some(48_000), 1, None)
        .unwrap();
    let tid = ed.document().alloc_track_id();
    ed.execute(Command::AddTrack(Track::new(tid, name)))
        .unwrap();
    let cid = ed.document().alloc_clip_id();
    ed.execute(Command::AddClip(Clip::audio(cid, name, media)))
        .unwrap();
    let rid = ed.document().alloc_region_id();
    ed.execute(Command::AddRegion(
        kss_core::Region::new(
            rid,
            tid,
            cid,
            name,
            SamplePos(start),
            SamplePos(offset as i64),
            length,
            fade_in,
            fade_out,
        )
        .unwrap(),
    ))
    .unwrap();
}

#[test]
fn wav_pcm16_roundtrip_and_rejects_broken_headers() {
    let mut buf = AudioBuffer::new(48_000, 2, 4).unwrap();
    for (i, s) in buf.samples_mut().iter_mut().enumerate() {
        *s = if i % 2 == 0 { 0.5 } else { -0.25 };
    }
    let bytes = encode_wav_pcm16(&buf);
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(&bytes[8..12], b"WAVE");
    let decoded = decode_wav(&bytes).unwrap();
    assert_eq!(decoded.sample_rate(), 48_000);
    assert_eq!(decoded.channels(), 2);
    assert_eq!(decoded.frames(), 4);
    for (a, b) in buf.samples().iter().zip(decoded.samples()) {
        assert!((a - b).abs() < 1.0 / 32767.0 + 1e-6, "{a} vs {b}");
    }
    assert!(decode_wav(b"not a wav").is_err());
    assert!(decode_wav(&bytes[..20]).is_err());

    // float32 WAV もデコードできる。
    let mut fwav = Vec::new();
    fwav.extend_from_slice(b"RIFF");
    let data_len = 8u32;
    fwav.extend_from_slice(&(36 + data_len).to_le_bytes());
    fwav.extend_from_slice(b"WAVEfmt ");
    fwav.extend_from_slice(&16u32.to_le_bytes());
    fwav.extend_from_slice(&3u16.to_le_bytes());
    fwav.extend_from_slice(&1u16.to_le_bytes());
    fwav.extend_from_slice(&48_000u32.to_le_bytes());
    fwav.extend_from_slice(&(48_000u32 * 4).to_le_bytes());
    fwav.extend_from_slice(&4u16.to_le_bytes());
    fwav.extend_from_slice(&32u16.to_le_bytes());
    fwav.extend_from_slice(b"data");
    fwav.extend_from_slice(&data_len.to_le_bytes());
    fwav.extend_from_slice(&0.25f32.to_le_bytes());
    fwav.extend_from_slice(&(-0.5f32).to_le_bytes());
    let fdec = decode_wav(&fwav).unwrap();
    assert_eq!(fdec.frames(), 2);
    assert_eq!(fdec.samples(), &[0.25, -0.5]);
}

#[test]
fn trim_fade_gain_is_non_destructive_and_deterministic() {
    let mut source = AudioBuffer::new(48_000, 1, 10).unwrap();
    source.samples_mut().fill(1.0);
    let original = source.clone();
    let params = ProcessParams {
        offset_frames: 2,
        length_frames: Some(5),
        fade_in_frames: 2,
        fade_out_frames: 2,
        gain_db: 0.0,
    };
    let out = render_processed(&source, &params).unwrap();
    assert_eq!(out.frames(), 5);
    assert_eq!(out.channels(), 1);
    let s = out.samples();
    assert_eq!(s[0], 0.0);
    assert_eq!(s[1], 0.5);
    assert_eq!(s[2], 1.0);
    assert_eq!(s[3], 0.5);
    assert_eq!(s[4], 0.0);
    // 原本は変更されない。
    assert_eq!(source, original);

    // ゲイン -6.0206 dB ≒ 0.5 倍。
    let half = render_processed(
        &source,
        &ProcessParams {
            offset_frames: 2,
            length_frames: Some(1),
            fade_in_frames: 0,
            fade_out_frames: 0,
            gain_db: -6.020_599_913_279_624,
        },
    )
    .unwrap();
    assert!((half.samples()[0] - 0.5).abs() < 1e-5);

    // 決定論性: 2 回のレンダとエンコードがバイト一致。
    let again = render_processed(&source, &params).unwrap();
    assert_eq!(out, again);
    assert_eq!(encode_wav_pcm16(&out), encode_wav_pcm16(&again));

    // 不正パラメータ。
    assert!(
        render_processed(
            &source,
            &ProcessParams {
                fade_in_frames: 6,
                ..params
            }
        )
        .is_err()
    );
    assert!(
        render_processed(
            &source,
            &ProcessParams {
                gain_db: f64::NAN,
                ..params
            }
        )
        .is_err()
    );
    assert!(
        render_processed(
            &source,
            &ProcessParams {
                length_frames: Some(0),
                ..params
            }
        )
        .is_err()
    );
    // 出力長がソース残りを超える分は無音で埋まる。
    let padded = render_processed(
        &source,
        &ProcessParams {
            offset_frames: 8,
            length_frames: Some(4),
            ..ProcessParams::default()
        },
    )
    .unwrap();
    assert_eq!(padded.samples(), &[1.0, 1.0, 0.0, 0.0]);
}

#[test]
fn offline_document_render_mixes_non_destructively_and_is_deterministic() {
    let mut ed = Editor::new(doc_with_tempo());
    add_audio_region(
        &mut ed,
        "a.wav",
        constant_wav_bytes(48_000, 1, 100, 0.5),
        1000,
        10,
        20,
        4,
        4,
    );
    add_audio_region(
        &mut ed,
        "b.wav",
        constant_wav_bytes(48_000, 1, 100, 0.25),
        2000,
        0,
        50,
        0,
        0,
    );
    // 2 本目のトラックをミュートする。
    let track2 = ed.document().tracks().nth(1).unwrap().id();
    ed.execute(Command::UpdateTrack {
        id: track2,
        name: "b.wav".into(),
        muted: true,
        solo: false,
    })
    .unwrap();

    let media_id = match ed.document().clips().next().unwrap().kind() {
        kss_core::ClipKind::Audio { media_id } => media_id,
        _ => panic!("audio clip expected"),
    };
    let before_bytes = ed
        .document()
        .media_store()
        .bytes(media_id)
        .unwrap()
        .to_vec();

    let engine = Engine::from_document(ed.document()).unwrap();
    assert_eq!(engine.sample_rate(), 48_000);
    assert_eq!(engine.channels(), 2);
    assert_eq!(engine.audio_region_count(), 1, "muted region excluded");
    let out = engine.render_offline(1030).unwrap();
    assert_eq!(out.frames(), 1030);
    assert_eq!(out.channels(), 2);
    // リージョン前後は無音、内部は非無音。
    assert!(out.frame_range_is_silent(0..1000));
    assert!(out.rms() > 0.01);
    let window = AudioBuffer::from_samples(
        48_000,
        2,
        (1000..1020)
            .flat_map(|f| [out.sample(f, 0), out.sample(f, 1)])
            .collect(),
    )
    .unwrap();
    assert!(window.sample(0, 0).abs() < 1e-9);
    assert!(window.sample(19, 0).abs() < 1e-9);
    assert!(window.sample(5, 0) > 0.4);
    assert!(out.frame_range_is_silent(1020..1030));

    // リージョンのフェード込みレンダと一致する（モノ→ステレオ複製）。
    let source = decode_wav(&constant_wav_bytes(48_000, 1, 100, 0.5)).unwrap();
    let direct = render_processed(
        &source,
        &ProcessParams {
            offset_frames: 10,
            length_frames: Some(20),
            fade_in_frames: 4,
            fade_out_frames: 4,
            gain_db: 0.0,
        },
    )
    .unwrap();
    for i in 0..20 {
        assert!((window.sample(i, 0) - direct.samples()[i]).abs() < 1e-7);
    }

    // 2 回レンダが完全一致（決定論）。
    let again = engine.render_offline(1030).unwrap();
    assert_eq!(out.samples(), again.samples());
    assert_eq!(
        encode_wav_pcm16(&out),
        encode_wav_pcm16(&again),
        "rendered WAV bytes are deterministic"
    );
    // メディア原本は不変。
    ed.document().media_store().verify_all().unwrap();
    assert_eq!(
        ed.document().media_store().bytes(media_id).unwrap(),
        before_bytes.as_slice()
    );
}

#[test]
fn midi_events_follow_tempo_map_and_order() {
    let mut ed = Editor::new(doc_with_tempo());
    let cid = ed.document().alloc_clip_id();
    ed.execute(Command::AddClip(Clip::midi(cid, "piano")))
        .unwrap();
    let n1 = ed.document().alloc_note_id();
    ed.execute(Command::AddNote(
        Note::new(n1, cid, TickPos(0), 480, 60, 100).unwrap(),
    ))
    .unwrap();
    let n2 = ed.document().alloc_note_id();
    ed.execute(Command::AddNote(
        Note::new(n2, cid, TickPos(480), 480, 64, 90).unwrap(),
    ))
    .unwrap();

    let events = midi_events_from_document(ed.document());
    assert_eq!(
        events,
        vec![
            MidiEvent {
                sample: SamplePos(0),
                kind: MidiEventKind::NoteOn {
                    note: 60,
                    velocity: 100
                }
            },
            MidiEvent {
                sample: SamplePos(12_000),
                kind: MidiEventKind::NoteOff { note: 60 }
            },
            MidiEvent {
                sample: SamplePos(12_000),
                kind: MidiEventKind::NoteOn {
                    note: 64,
                    velocity: 90
                }
            },
            MidiEvent {
                sample: SamplePos(24_000),
                kind: MidiEventKind::NoteOff { note: 64 }
            },
        ]
    );

    // テンポを 60 BPM へ変更するとサンプル位置が追従する。
    ed.execute(Command::UpsertTempoEvent {
        tick: TickPos(0),
        bpm: bpm(60.0),
    })
    .unwrap();
    let slow = midi_events_from_document(ed.document());
    assert_eq!(slow[0].sample, SamplePos(0));
    assert_eq!(slow[1].sample, SamplePos(24_000));
    assert_eq!(slow[2].sample, SamplePos(24_000));
    assert_eq!(slow[3].sample, SamplePos(48_000));

    // コアのテンポマップ変換も整合。
    let map: TempoMap = TempoMap::from_events(
        SampleRate::new(48_000).unwrap(),
        vec![TempoEvent {
            tick: TickPos(0),
            bpm: bpm(60.0),
        }],
    )
    .unwrap();
    assert_eq!(map.ticks_to_samples(TickPos(960)), SamplePos(48_000));
    assert_eq!(
        ed.document().tempo_map().ticks_to_samples(TickPos(480)),
        SamplePos(24_000)
    );
    ed.undo().unwrap();
    assert_eq!(
        ed.document().tempo_map().ticks_to_samples(TickPos(480)),
        SamplePos(12_000)
    );
}

#[test]
fn transport_advances_sample_accurately_and_wraps_loop() {
    let mut t = Transport::new();
    assert_eq!(t.position(), SamplePos(0));
    assert!(!t.is_playing());
    assert!(t.next_span(100).is_none());
    t.play();
    assert_eq!(t.next_span(100), Some((SamplePos(0), 100)));
    t.consume(100);
    assert_eq!(t.advance(25), SamplePos(125));
    t.seek(SamplePos(0));
    t.set_loop(Some((SamplePos(100), SamplePos(250)))).unwrap();
    assert_eq!(t.next_span(100), Some((SamplePos(0), 100)));
    t.consume(100);
    assert_eq!(t.next_span(100), Some((SamplePos(100), 100)));
    t.consume(100);
    assert_eq!(t.next_span(100), Some((SamplePos(200), 50)));
    t.consume(50);
    assert_eq!(t.position(), SamplePos(100), "wrap to loop start");
    assert_eq!(t.next_span(1000), Some((SamplePos(100), 150)));
    t.consume(150);
    assert_eq!(t.position(), SamplePos(100));
    t.stop();
    assert!(t.next_span(100).is_none());
    assert_eq!(
        t.advance(500),
        SamplePos(100),
        "stopped transport does not advance"
    );
    assert!(t.set_loop(Some((SamplePos(10), SamplePos(10)))).is_err());
    t.set_loop(None).unwrap();
}

#[test]
fn playback_buffer_path_is_block_size_invariant_and_supports_loop() {
    let mut ed = Editor::new(doc_with_tempo());
    add_audio_region(
        &mut ed,
        "tone.wav",
        constant_wav_bytes(48_000, 1, 500, 0.4),
        500,
        0,
        2500,
        200,
        200,
    );
    // MIDI ノートも同じシーンへ入れる。
    let midi_clip = ed.document().alloc_clip_id();
    ed.execute(Command::AddClip(Clip::midi(midi_clip, "midi")))
        .unwrap();
    let note_id = ed.document().alloc_note_id();
    ed.execute(Command::AddNote(
        Note::new(note_id, midi_clip, TickPos(0), 240, 69, 127).unwrap(),
    ))
    .unwrap();

    let engine = Engine::from_document(ed.document()).unwrap();
    assert_eq!(engine.midi_events().len(), 2);
    let total_frames = 6000usize;
    let offline = engine.render_offline(total_frames as u64).unwrap();
    assert!(!offline.is_silent());
    assert!(offline.peak() > 0.05);

    let render_with_block_size = |block: usize| -> (Vec<f32>, SamplePos) {
        let mut playback = Playback::new(engine.clone()).unwrap();
        playback.play();
        let mut out = Vec::new();
        let mut remaining = total_frames;
        while remaining > 0 {
            let frames = block.min(remaining);
            let mut buf = vec![0.0_f32; frames * engine.channels() as usize];
            playback.process_block(&mut buf, frames).unwrap();
            out.extend_from_slice(&buf);
            remaining -= frames;
        }
        (out, playback.position())
    };

    for block in [1usize, 37, 256, 1024, 4096, total_frames] {
        let (samples, pos) = render_with_block_size(block);
        assert_eq!(pos, SamplePos(total_frames as i64));
        assert_eq!(
            samples,
            offline.samples(),
            "block size {block} must match single-pass render"
        );
    }

    // 停止中は無音で位置は進まない。
    let mut stopped = Playback::new(engine.clone()).unwrap();
    let mut buf = vec![1.0_f32; 100 * 2];
    stopped.process_block(&mut buf, 100).unwrap();
    assert!(buf.iter().all(|&s| s == 0.0));
    assert_eq!(stopped.position(), SamplePos(0));
    // 出力バッファ不足はエラー。
    assert!(stopped.process_block(&mut buf[..10], 100).is_err());

    // ループ再生もブロックサイズ非依存。
    let render_loop = |block: usize| -> (Vec<f32>, SamplePos) {
        let mut playback = Playback::new(engine.clone()).unwrap();
        playback
            .set_loop(Some((SamplePos(500), SamplePos(2000))))
            .unwrap();
        playback.play();
        let frames_total = 3000usize;
        let mut out = Vec::new();
        let mut remaining = frames_total;
        while remaining > 0 {
            let frames = block.min(remaining);
            let mut buf = vec![0.0_f32; frames * 2];
            playback.process_block(&mut buf, frames).unwrap();
            out.extend_from_slice(&buf);
            remaining -= frames;
        }
        (out, playback.position())
    };
    let (loop_a, pos_a) = render_loop(100);
    let (loop_b, pos_b) = render_loop(37);
    assert_eq!(loop_a, loop_b);
    assert_eq!(pos_a, SamplePos(1500));
    assert_eq!(pos_b, SamplePos(1500));
    assert!(loop_a.iter().any(|&s| s != 0.0));
}

#[test]
fn reference_tone_is_deterministic_and_non_silent() {
    let a = reference_tone(48_000, 2, 4800, 440.0).unwrap();
    let b = reference_tone(48_000, 2, 4800, 440.0).unwrap();
    assert_eq!(a, b);
    assert!(a.rms() > 0.1);
    assert!(reference_tone(48_000, 2, 10, 0.0).is_err());
    assert!(reference_tone(48_000, 2, 10, 30_000.0).is_err());
}

#[test]
fn offline_render_applies_track_gain_pan_master_and_mute_solo() {
    use kss_core::Command as CoreCommand;
    let mut ed = Editor::new(doc_with_tempo());
    // 左に定数波 0.5、右に定数波 -0.25 を置く。
    add_audio_region(
        &mut ed,
        "left.wav",
        constant_wav_bytes(48_000, 1, 100, 0.5),
        0,
        0,
        100,
        0,
        0,
    );
    add_audio_region(
        &mut ed,
        "right.wav",
        constant_wav_bytes(48_000, 1, 100, -0.25),
        0,
        0,
        100,
        0,
        0,
    );
    let tracks: Vec<kss_core::TrackId> = ed.document().tracks().map(|t| t.id()).collect();
    assert_eq!(tracks.len(), 2);
    // 1 本目を -6.0206dB（約 0.5倍）＋左パンのみに、2 本目を右パンのみに。
    ed.execute(CoreCommand::SetTrackMix {
        id: tracks[0],
        gain_db: -6.020_599_913_279_624,
        pan: -1.0,
    })
    .unwrap();
    ed.execute(CoreCommand::SetTrackMix {
        id: tracks[1],
        gain_db: 0.0,
        pan: 1.0,
    })
    .unwrap();

    let engine = Engine::from_document(ed.document()).unwrap();
    let out = engine.render_offline(100).unwrap();
    // media 1: 0.5 * 0.5 = 0.25 左のみ; media 2: -0.25 右のみ。
    for frame in 0..100 {
        assert!(
            (out.sample(frame, 0) - 0.25).abs() < 1e-5,
            "frame {frame} left {}",
            out.sample(frame, 0)
        );
        assert!(
            (out.sample(frame, 1) + 0.25).abs() < 1e-5,
            "frame {frame} right {}",
            out.sample(frame, 1)
        );
    }

    // マスター -6.0206dB で両方半分。
    ed.execute(CoreCommand::SetMasterGain {
        gain_db: -6.020_599_913_279_624,
    })
    .unwrap();
    let engine = Engine::from_document(ed.document()).unwrap();
    let out = engine.render_offline(10).unwrap();
    for frame in 0..10 {
        assert!(
            (out.sample(frame, 0) - 0.125).abs() < 1e-5,
            "master left {}",
            out.sample(frame, 0)
        );
        assert!(
            (out.sample(frame, 1) + 0.125).abs() < 1e-5,
            "master right {}",
            out.sample(frame, 1)
        );
    }

    // ソロで 1 本目だけ。
    ed.execute(CoreCommand::UpdateTrack {
        id: tracks[0],
        name: "left.wav".into(),
        muted: false,
        solo: true,
    })
    .unwrap();
    let engine = Engine::from_document(ed.document()).unwrap();
    assert_eq!(
        engine.audio_region_count(),
        1,
        "solo excludes non-solo tracks"
    );
    // 両トラックとも solo=false の 2本目は非可聴、1本目のみ（total regions 1）。
    let out = engine.render_offline(10).unwrap();
    for frame in 0..10 {
        assert!(
            (out.sample(frame, 0) - 0.125).abs() < 1e-5,
            "solo left {}",
            out.sample(frame, 0)
        );
        assert!(
            out.sample(frame, 1).abs() < 1e-9,
            "solo right must be silent, got {}",
            out.sample(frame, 1)
        );
    }
}
