use kss_core::{MediaId, MediaStore};
use kss_engine::AudioBuffer;
use kss_mad::*;
use serde_json::{Value, json};

fn media_with_frames(frames: u64) -> (MediaStore, MediaId) {
    let mut store = MediaStore::new();
    let id = store
        .import_bytes(
            "source.wav",
            b"fake-wave-bytes".to_vec(),
            Some(48_000),
            2,
            Some(frames),
        )
        .unwrap();
    (store, id)
}

fn slice(id: &str, media_id: MediaId) -> MadSlice {
    MadSlice::new(id, format!("{id}.wav"), media_id, 0, 1000)
}

#[test]
fn default_state_matches_spec() {
    let state = MadState::default();
    assert!(state.slices.is_empty());
    assert_eq!(state.pads, std::array::from_fn::<_, MAD_PADS, _>(|_| None));
    assert_eq!(state.pattern.bpm, 120.0);
    assert_eq!(state.pattern.selected_step, 0);
    assert_eq!(state.pattern.steps.len(), MAD_PATTERN_STEPS);
    for step in &state.pattern.steps {
        assert!(!step.on);
        assert_eq!(step.slice, None);
        assert_eq!(step.pitch, 0);
        assert_eq!(step.velocity, 100);
    }
    assert_eq!(state.selected_slice, None);
    assert!(!state.can_undo());
    assert!(!state.can_redo());
}

#[test]
fn add_update_delete_slice_with_atomic_reference_restore() {
    let (media, media_id) = media_with_frames(48_000);
    let mut state = MadState::new();
    let s1 = slice("s1", media_id);
    state.add_slice(s1.clone(), &media).unwrap();
    state.add_slice(slice("s2", media_id), &media).unwrap();
    state.assign_pad(0, Some(SliceId::new("s1"))).unwrap();
    state.toggle_step(0, Some(SliceId::new("s1"))).unwrap();
    assert!(state.pattern.steps[0].on);
    assert_eq!(state.pattern.steps[0].slice, Some(SliceId::new("s1")));

    let update = MadSliceUpdate {
        pitch: Some(7),
        stretch: Some(2.0),
        reverse: Some(true),
        gain_db: Some(-6.0),
        fade_in: Some(10),
        fade_out: Some(20),
        normalize: Some(true),
        name: Some("renamed.wav".into()),
        ..Default::default()
    };
    state
        .update_slice(&SliceId::new("s1"), update, &media)
        .unwrap();
    let updated = state.slice(&SliceId::new("s1")).unwrap();
    assert_eq!(updated.pitch, 7);
    assert_eq!(updated.stretch, 2.0);
    assert!(updated.reverse);
    assert_eq!(updated.gain_db, -6.0);
    assert_eq!(updated.name, "renamed.wav");

    state.delete_slice(&SliceId::new("s1")).unwrap();
    assert!(state.slice(&SliceId::new("s1")).is_none());
    assert_eq!(state.pads[0], None);
    assert_eq!(state.pattern.steps[0].slice, None);
    assert!(!state.pattern.steps[0].on);

    assert!(state.undo());
    let restored = state.slice(&SliceId::new("s1")).unwrap();
    assert_eq!(restored.name, "renamed.wav");
    assert_eq!(state.pads[0], Some(SliceId::new("s1")));
    assert_eq!(state.pattern.steps[0].slice, Some(SliceId::new("s1")));
    assert!(state.pattern.steps[0].on);

    assert!(state.undo());
    assert_eq!(state.slice(&SliceId::new("s1")).unwrap().pitch, 0);
    // Ensure original added slice is back at the base of history.
    while state.undo() {}
    assert!(state.slices.is_empty());
}

#[test]
fn failed_operations_do_not_change_state_or_history() {
    let (media, media_id) = media_with_frames(48_000);
    let mut state = MadState::new();
    state.add_slice(slice("s1", media_id), &media).unwrap();
    let snapshot = state.clone();
    let undo_len = state.undo_len();

    // Duplicate ID.
    assert!(state.add_slice(slice("s1", media_id), &media).is_err());
    // Missing media.
    let mut other = MediaStore::new();
    let other_id = other
        .import_bytes("x.wav", b"x".to_vec(), Some(48_000), 2, Some(100))
        .unwrap();
    let mut bad = state.clone();
    assert!(bad.add_slice(slice("s2", other_id), &media).is_err());
    // Out of bounds range.
    let mut s = slice("s2", media_id);
    s.end = 50_000;
    assert!(state.add_slice(s, &media).is_err());
    // Out of range params.
    let mut s = slice("s2", media_id);
    s.pitch = 25;
    assert!(state.add_slice(s, &media).is_err());
    let mut s = slice("s2", media_id);
    s.stretch = 4.1;
    assert!(state.add_slice(s, &media).is_err());
    let mut s = slice("s2", media_id);
    s.gain_db = -61.0;
    assert!(state.add_slice(s, &media).is_err());
    // Invalid id / empty name.
    let mut s = slice("bad id!", media_id);
    assert!(state.add_slice(s.clone(), &media).is_err());
    s.id = SliceId::new("s2");
    s.name.clear();
    assert!(state.add_slice(s, &media).is_err());

    // Updating to invalid range fails without change.
    assert!(
        state
            .update_slice(
                &SliceId::new("s1"),
                MadSliceUpdate {
                    end: Some(0),
                    ..Default::default()
                },
                &media
            )
            .is_err()
    );
    // Delete missing.
    assert!(state.delete_slice(&SliceId::new("missing")).is_err());
    // Pad bounds and missing slice.
    assert!(state.assign_pad(MAD_PADS, None).is_err());
    assert!(state.assign_pad(0, Some(SliceId::new("missing"))).is_err());
    // Step bounds, missing slice, ranges.
    assert!(state.toggle_step(MAD_PATTERN_STEPS, None).is_err());
    assert!(state.toggle_step(0, None).is_err());
    assert!(state.set_step_pitch(0, 25).is_err());
    assert!(state.set_step_velocity(0, 0).is_err());
    assert!(state.set_step_velocity(0, 128).is_err());
    assert!(state.select_step(MAD_PATTERN_STEPS).is_err());
    // BPM bounds and non-finite.
    assert!(state.set_bpm(19.9).is_err());
    assert!(state.set_bpm(400.1).is_err());
    assert!(state.set_bpm(f64::NAN).is_err());
    assert!(state.set_bpm(f64::INFINITY).is_err());
    // Select missing slice.
    assert!(state.select_slice(Some(SliceId::new("missing"))).is_err());
    // Split bounds.
    assert!(state.split_slice(&SliceId::new("s1"), 0).is_err());
    assert!(state.split_slice(&SliceId::new("s1"), 1000).is_err());

    assert_eq!(state, snapshot);
    assert_eq!(state.undo_len(), undo_len);
}

#[test]
fn split_slice_is_one_undo_step_and_preserves_params() {
    let (media, media_id) = media_with_frames(48_000);
    let mut state = MadState::new();
    let mut original = slice("s1", media_id);
    original.pitch = -3;
    state.add_slice(original, &media).unwrap();
    let before_undo = state.undo_len();
    let new_id = state.split_slice(&SliceId::new("s1"), 400).unwrap();
    assert_eq!(new_id, SliceId::new("s2"));
    assert_eq!(state.slices.len(), 2);
    assert_eq!(state.slices[0].start, 0);
    assert_eq!(state.slices[0].end, 400);
    assert_eq!(state.slices[1].start, 400);
    assert_eq!(state.slices[1].end, 1000);
    assert_eq!(state.slices[1].pitch, -3);
    assert_eq!(state.undo_len(), before_undo + 1);
    assert!(state.undo());
    assert_eq!(state.slices.len(), 1);
    assert_eq!(state.slices[0].end, 1000);
}

#[test]
fn undo_redo_redo_discard_and_history_limit() {
    let mut state = MadState::new();
    for i in 0..5 {
        state.set_bpm(120.0 + i as f64).unwrap();
    }
    assert_eq!(state.pattern.bpm, 124.0);
    assert!(state.undo());
    assert_eq!(state.pattern.bpm, 123.0);
    assert!(state.can_redo());
    // New edit discards redo.
    state.set_bpm(200.0).unwrap();
    assert_eq!(state.pattern.bpm, 200.0);
    assert!(!state.can_redo());
    assert!(!state.redo());

    let mut state = MadState::new();
    for i in 0..(MAD_HISTORY_LIMIT + 10) {
        state.set_bpm(20.0 + (i as f64 % 300.0)).unwrap();
    }
    assert_eq!(state.undo_len(), MAD_HISTORY_LIMIT);
    let mut count = 0;
    while state.undo() {
        count += 1;
    }
    assert_eq!(count, MAD_HISTORY_LIMIT);
    assert!(state.can_redo());
    let mut redo_count = 0;
    while state.redo() {
        redo_count += 1;
    }
    assert_eq!(redo_count, MAD_HISTORY_LIMIT);
}

#[test]
fn auto_slice_ranges_adds_batch_in_one_history_and_names() {
    let (media, media_id) = media_with_frames(48_000);
    let mut state = MadState::new();
    let ranges = [
        FrameRange { start: 0, end: 100 },
        FrameRange {
            start: 200,
            end: 500,
        },
    ];
    let ids = state.auto_slice_ranges(&media, media_id, &ranges).unwrap();
    assert_eq!(ids, vec![SliceId::new("s1"), SliceId::new("s2")]);
    assert_eq!(state.slices[0].name, "source.wav #1");
    assert_eq!(state.slices[1].name, "source.wav #2");
    assert_eq!(state.slices[0].pitch, 0);
    assert_eq!(state.slices[0].stretch, 1.0);
    assert_eq!(state.undo_len(), 1);

    // Empty ranges fail unchanged.
    let snapshot = state.clone();
    assert!(state.auto_slice_ranges(&media, media_id, &[]).is_err());
    assert_eq!(state, snapshot);

    // Existing IDs are not reused.
    state.slices[0].end = 50;
    let ids2 = state
        .auto_slice_ranges(
            &media,
            media_id,
            &[FrameRange {
                start: 600,
                end: 700,
            }],
        )
        .unwrap();
    assert_eq!(ids2, vec![SliceId::new("s3")]);
    assert_eq!(state.slices[2].name, "source.wav #1");

    state.undo();
    assert_eq!(state.slices.len(), 2);
    state.undo();
    assert!(state.slices.is_empty());
}

#[test]
fn pad_and_step_operations_and_selection_are_not_history() {
    let (media, media_id) = media_with_frames(48_000);
    let mut state = MadState::new();
    state.add_slice(slice("s1", media_id), &media).unwrap();
    state.add_slice(slice("s2", media_id), &media).unwrap();
    state.select_slice(Some(SliceId::new("s1"))).unwrap();
    state.select_step(3).unwrap();
    assert_eq!(state.undo_len(), 2);

    // Toggle on uses selected slice when step has none.
    state.toggle_step(1, None).unwrap();
    assert!(state.pattern.steps[1].on);
    assert_eq!(state.pattern.steps[1].slice, Some(SliceId::new("s1")));
    // Toggle off keeps slice.
    state.toggle_step(1, None).unwrap();
    assert!(!state.pattern.steps[1].on);
    assert_eq!(state.pattern.steps[1].slice, Some(SliceId::new("s1")));
    // Set slice, pitch, velocity.
    state.set_step_slice(1, Some(SliceId::new("s2"))).unwrap();
    state.set_step_on(1, true).unwrap();
    state.set_step_pitch(1, -24).unwrap();
    state.set_step_velocity(1, 127).unwrap();
    assert_eq!(state.pattern.steps[1].slice, Some(SliceId::new("s2")));
    assert_eq!(state.pattern.steps[1].pitch, -24);
    assert_eq!(state.pattern.steps[1].velocity, 127);

    // Clearing slice turns step off.
    state.set_step_slice(1, None).unwrap();
    assert!(!state.pattern.steps[1].on);
    assert_eq!(state.pattern.steps[1].slice, None);

    // Assign pad and clear.
    state.assign_pad(7, Some(SliceId::new("s2"))).unwrap();
    assert_eq!(state.pads[7], Some(SliceId::new("s2")));
    state.assign_pad(7, None).unwrap();
    assert_eq!(state.pads[7], None);

    // Clear pattern turns all off but keeps slices.
    state.toggle_step(2, Some(SliceId::new("s1"))).unwrap();
    state.clear_pattern().unwrap();
    assert!(state.pattern.steps.iter().all(|s| !s.on));
    assert_eq!(state.pattern.steps[2].slice, Some(SliceId::new("s1")));

    // Selection changes never add history.
    let undo_len = state.undo_len();
    state.select_slice(Some(SliceId::new("s2"))).unwrap();
    state.select_step(9).unwrap();
    assert_eq!(state.undo_len(), undo_len);
    assert_eq!(state.pattern.selected_step, 9);
}

fn sample_state(media_id: MediaId) -> MadState {
    let mut state = MadState::new();
    let mut s1 = slice("s1", media_id);
    s1.pitch = 3;
    s1.stretch = 1.5;
    s1.reverse = true;
    s1.gain_db = -2.5;
    s1.fade_in = 12;
    s1.fade_out = 34;
    s1.normalize = true;
    state.slices.push(s1);
    state.pads[0] = Some(SliceId::new("s1"));
    state.pattern.bpm = 133.0;
    state.pattern.selected_step = 5;
    state.pattern.steps[0] = MadStep {
        on: true,
        slice: Some(SliceId::new("s1")),
        pitch: 2,
        velocity: 90,
    };
    state.pattern.steps[1] = MadStep {
        on: false,
        slice: Some(SliceId::new("s1")),
        pitch: -2,
        velocity: 127,
    };
    state
}

#[test]
fn json_roundtrip_and_default_compatibility() {
    let (media, media_id) = media_with_frames(48_000);
    let state = sample_state(media_id);
    let value = mad_to_json(&state);
    assert_eq!(value["version"], json!(1));
    assert_eq!(value["slices"].as_array().unwrap().len(), 1);
    assert_eq!(value["pads"].as_array().unwrap().len(), 8);
    assert_eq!(value["pattern"]["steps"].as_array().unwrap().len(), 16);
    assert_eq!(value["pattern"]["selected_step"], json!(5));
    let parsed = mad_from_json(&value, &media).unwrap();
    assert_eq!(parsed, state);
    let parsed_from_str = mad_from_json_str(&mad_to_json_string(&state).unwrap(), &media).unwrap();
    assert_eq!(parsed_from_str, state);

    // Missing/null -> empty default without warning.
    assert_eq!(
        mad_from_json(&json!(null), &media).unwrap(),
        MadState::default()
    );

    // selected_step may be omitted.
    let mut v = mad_to_json(&state);
    v["pattern"]
        .as_object_mut()
        .unwrap()
        .remove("selected_step");
    let parsed = mad_from_json(&v, &media).unwrap();
    assert_eq!(parsed.pattern.selected_step, 0);
}

#[test]
fn json_rejects_corrupt_values_and_preserves_current_state() {
    let (media, media_id) = media_with_frames(48_000);
    let valid = mad_to_json(&sample_state(media_id));
    let mut current = sample_state(media_id);

    let cases: Vec<(&str, Value)> = vec![
        ("not object", json!([])),
        ("missing version", {
            let mut v = valid.clone();
            v.as_object_mut().unwrap().remove("version");
            v
        }),
        ("unknown version", {
            let mut v = valid.clone();
            v["version"] = json!(2);
            v
        }),
        ("duplicate slice id", {
            let mut v = valid.clone();
            let dup = v["slices"][0].clone();
            v["slices"].as_array_mut().unwrap().push(dup);
            v
        }),
        ("bad slice id", {
            let mut v = valid.clone();
            v["slices"][0]["id"] = json!("bad id");
            v
        }),
        ("empty name", {
            let mut v = valid.clone();
            v["slices"][0]["name"] = json!("");
            v
        }),
        ("name too long", {
            let mut v = valid.clone();
            v["slices"][0]["name"] = json!("a".repeat(201));
            v
        }),
        ("missing media", {
            let mut v = valid.clone();
            v["slices"][0]["media_id"] = json!("0".repeat(64));
            v
        }),
        ("uppercase media id", {
            let mut v = valid.clone();
            v["slices"][0]["media_id"] = json!(media_id.to_hex().to_uppercase());
            v
        }),
        ("start >= end", {
            let mut v = valid.clone();
            v["slices"][0]["start"] = json!(1000);
            v["slices"][0]["end"] = json!(1000);
            v
        }),
        ("end beyond frame_count", {
            let mut v = valid.clone();
            v["slices"][0]["end"] = json!(50_000);
            v
        }),
        ("pitch out of range", {
            let mut v = valid.clone();
            v["slices"][0]["pitch"] = json!(25);
            v
        }),
        ("stretch out of range", {
            let mut v = valid.clone();
            v["slices"][0]["stretch"] = json!(4.5);
            v
        }),
        ("gain out of range", {
            let mut v = valid.clone();
            v["slices"][0]["gain_db"] = json!(30.0);
            v
        }),
        ("negative fade", {
            let mut v = valid.clone();
            v["slices"][0]["fade_in"] = json!(-1);
            v
        }),
        ("pads wrong length", {
            let mut v = valid.clone();
            v["pads"].as_array_mut().unwrap().pop();
            v
        }),
        ("pad unknown slice", {
            let mut v = valid.clone();
            v["pads"][0] = json!("missing");
            v
        }),
        ("missing pattern field", {
            let mut v = valid.clone();
            v["pattern"].as_object_mut().unwrap().remove("steps");
            v
        }),
        ("steps wrong length", {
            let mut v = valid.clone();
            v["pattern"]["steps"].as_array_mut().unwrap().pop();
            v
        }),
        ("bpm out of range", {
            let mut v = valid.clone();
            v["pattern"]["bpm"] = json!(401.0);
            v
        }),
        ("selected_step out of range", {
            let mut v = valid.clone();
            v["pattern"]["selected_step"] = json!(16);
            v
        }),
        ("step on with null slice", {
            let mut v = valid.clone();
            v["pattern"]["steps"][0]["slice"] = json!(null);
            v
        }),
        ("step unknown slice", {
            let mut v = valid.clone();
            v["pattern"]["steps"][1]["slice"] = json!("missing");
            v
        }),
        ("step pitch out of range", {
            let mut v = valid.clone();
            v["pattern"]["steps"][0]["pitch"] = json!(-25);
            v
        }),
        ("step velocity zero", {
            let mut v = valid.clone();
            v["pattern"]["steps"][0]["velocity"] = json!(0);
            v
        }),
    ];

    for (label, value) in cases {
        assert!(
            mad_from_json(&value, &media).is_err(),
            "expected failure for {label}"
        );
        // Current editing state stays intact.
        assert_eq!(current, sample_state(media_id));
        current = sample_state(media_id);
    }
    assert!(mad_from_json_str("{not json", &media).is_err());
}

#[test]
fn replace_with_validates_and_clears_history() {
    let (media, media_id) = media_with_frames(48_000);
    let mut state = MadState::new();
    state.set_bpm(150.0).unwrap();
    assert_eq!(state.undo_len(), 1);
    let replacement = sample_state(media_id);
    state.replace_with(replacement.clone(), &media).unwrap();
    assert_eq!(state, replacement);
    assert!(!state.can_undo());
    assert!(!state.can_redo());

    let mut bad = state.clone();
    bad.pads[0] = Some(SliceId::new("missing"));
    let snapshot = state.clone();
    assert!(state.replace_with(bad, &media).is_err());
    assert_eq!(state, snapshot);
}

fn synth_audio(sr: u32, frames: usize) -> AudioBuffer {
    let mut buffer = AudioBuffer::new(sr, 1, frames).unwrap();
    let samples = buffer.samples_mut();
    for (i, sample) in samples.iter_mut().enumerate() {
        // Quiet in [0, 0.2s), loud in [0.2, 0.5s), quiet [0.5, 0.8s), loud [0.8, 1.0s)
        let t = i as f64 / sr as f64;
        let loud = (0.2..0.5).contains(&t) || t >= 0.8;
        *sample = if loud { 0.5 } else { 0.0 };
    }
    buffer
}

#[test]
fn silence_detection_finds_ranges_and_respects_min_gap() {
    let sr = 1000;
    let audio = synth_audio(sr, 1000);
    let params = SilenceDetectParams {
        window_ms: 20.0,
        hop_ms: 10.0,
        threshold_db: -45.0,
        min_silence_ms: 150.0,
        pad_ms: 20.0,
        min_slice_ms: 100.0,
    };
    params.validate().unwrap();
    let ranges = detect_silent_ranges(&audio, &params);
    assert_eq!(ranges.len(), 2);
    // Padding extends each side, clamped to source.
    assert!(ranges[0].start <= 180);
    assert!(ranges[0].end >= 500 && ranges[0].end <= 540);
    assert!(ranges[1].start >= 760 && ranges[1].start <= 800);
    assert_eq!(ranges[1].end, 1000);

    // A short 40 ms gap is bridged when min_silence is 150 ms.
    let mut short_gap = AudioBuffer::new(sr, 1, 1000).unwrap();
    for (i, sample) in short_gap.samples_mut().iter_mut().enumerate() {
        let t = i as f64 / sr as f64;
        let loud = (0.2..0.5).contains(&t) || (0.54..0.9).contains(&t);
        *sample = if loud { 0.5 } else { 0.0 };
    }
    let ranges = detect_silent_ranges(&short_gap, &params);
    assert_eq!(ranges.len(), 1);

    // All silent -> empty; all loud -> whole range.
    let silent = AudioBuffer::new(sr, 1, 1000).unwrap();
    assert!(detect_silent_ranges(&silent, &params).is_empty());
    let mut loud = AudioBuffer::new(sr, 1, 1000).unwrap();
    loud.samples_mut().fill(0.5);
    let ranges = detect_silent_ranges(&loud, &params);
    assert_eq!(
        ranges,
        vec![FrameRange {
            start: 0,
            end: 1000
        }]
    );

    // Invalid params rejected by state operation.
    let (media, media_id) = media_with_frames(1000);
    let mut state = MadState::new();
    let mut bad = params;
    bad.window_ms = 0.0;
    assert!(
        state
            .auto_slice_media(&media, media_id, &audio, bad)
            .is_err()
    );
    assert!(state.slices.is_empty());
    let ids = state
        .auto_slice_media(&media, media_id, &audio, params)
        .unwrap();
    assert_eq!(ids.len(), 2);
}

#[test]
fn wav_import_render_export_are_deterministic() {
    let sr = 48_000u32;
    let mut source = AudioBuffer::new(sr, 2, (sr / 4) as usize).unwrap();
    for frame in 0..source.frames() {
        let v = if frame % 48 < 24 { 0.25 } else { -0.25 };
        source.samples_mut()[frame * 2] = v;
        source.samples_mut()[frame * 2 + 1] = v * 0.5;
    }
    let wav_bytes = kss_engine::encode_wav_pcm16(&source);
    let mut store = MediaStore::new();
    let media_id = store
        .import_bytes_with_source(
            Some("/tmp/test.wav".into()),
            "test.wav",
            wav_bytes,
            Some(sr),
            2,
            Some(source.frames() as u64),
        )
        .unwrap();
    let mut state = MadState::new();
    let mut s = slice("s1", media_id);
    s.end = source.frames() as u64;
    state.add_slice(s, &store).unwrap();
    state.assign_pad(0, Some(SliceId::new("s1"))).unwrap();
    state.toggle_step(0, Some(SliceId::new("s1"))).unwrap();
    state.set_step_velocity(0, 64).unwrap();
    state.set_bpm(120.0).unwrap();

    let rendered = state.render_slice(&SliceId::new("s1"), &store, sr).unwrap();
    assert_eq!(rendered.channels(), 2);
    assert_eq!(rendered.frames(), source.frames());

    let pattern = state.render_pattern(1, &store, sr).unwrap();
    // 120 BPM, 16th notes -> 6000 frames per step, 16 steps = 96000 frames.
    assert_eq!(pattern.frames(), 96_000);
    let twice = state.render_pattern(1, &store, sr).unwrap();
    assert_eq!(
        kss_engine::encode_wav_pcm16(&pattern),
        kss_engine::encode_wav_pcm16(&twice)
    );

    let path = std::env::temp_dir().join(format!("kss-mad-export-test-{}.wav", std::process::id()));
    state.export_wav(2, &path, &store, sr).unwrap();
    let bytes_a = std::fs::read(&path).unwrap();
    state.export_wav(2, &path, &store, sr).unwrap();
    let bytes_b = std::fs::read(&path).unwrap();
    assert_eq!(bytes_a, bytes_b);
    assert_eq!(&bytes_a[0..4], b"RIFF");
    let decoded = kss_engine::decode_wav(&bytes_a).unwrap();
    assert_eq!(decoded.frames(), 96_000 * 2);
    let _ = std::fs::remove_file(&path);
}
