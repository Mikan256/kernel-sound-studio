use kss_core::{MediaId, MediaStore};
use kss_engine::{AudioBuffer, decode_wav, encode_wav_pcm16};
use kss_mad::*;

fn import_wav(store: &mut MediaStore, buffer: &AudioBuffer) -> MediaId {
    let name = "source.wav";
    let bytes = encode_wav_pcm16(buffer);
    store
        .import_bytes(
            name,
            bytes,
            Some(buffer.sample_rate()),
            buffer.channels(),
            Some(buffer.frames() as u64),
        )
        .unwrap()
}

fn stereo_tone(sr: u32, frames: usize) -> AudioBuffer {
    let mut buffer = AudioBuffer::new(sr, 2, frames).unwrap();
    for frame in 0..frames {
        let phase = std::f64::consts::TAU * 440.0 * frame as f64 / sr as f64;
        let v = (0.35 * phase.sin()) as f32;
        buffer.samples_mut()[frame * 2] = v;
        buffer.samples_mut()[frame * 2 + 1] = v * 0.5;
    }
    buffer
}

fn constant_audio(sr: u32, channels: u16, frames: usize, value: f32) -> AudioBuffer {
    let mut buffer = AudioBuffer::new(sr, channels, frames).unwrap();
    buffer.samples_mut().fill(value);
    buffer
}

fn slice_for(id: &str, media_id: MediaId, frames: usize) -> MadSlice {
    MadSlice::new(id, format!("{id}.wav"), media_id, 0, frames as u64)
}

#[test]
fn render_slice_is_non_silent_and_deterministic() {
    let sr = 48_000u32;
    let source = stereo_tone(sr, 4800);
    let mut store = MediaStore::new();
    let media_id = import_wav(&mut store, &source);
    let mut state = MadState::new();
    state
        .add_slice(slice_for("s1", media_id, source.frames()), &store)
        .unwrap();

    let id = SliceId::new("s1");
    let first = render_slice(&state, &store, &id, sr).unwrap();
    let second = render_slice(&state, &store, &id, sr).unwrap();
    assert_eq!(first.channels(), 2);
    assert_eq!(first.sample_rate(), sr);
    assert_eq!(first.frames(), source.frames());
    assert!(!first.is_silent());
    assert!(first.peak() > 0.1);
    assert_eq!(first, second);
    assert_eq!(
        encode_wav_pcm16(&first),
        encode_wav_pcm16(&second),
        "same bytes for repeated renders"
    );
    assert_eq!(
        first,
        state.render_slice(&id, &store, sr).unwrap(),
        "state helper matches free function"
    );
}

#[test]
fn render_slice_applies_pitch_stretch_reverse_and_finish_effects() {
    let sr = 48_000u32;
    let frames = 4800usize;
    let source = stereo_tone(sr, frames);
    let mut store = MediaStore::new();
    let media_id = import_wav(&mut store, &source);

    // Pitch and stretch change length and content deterministically.
    let mut state = MadState::new();
    let mut pitched = slice_for("s1", media_id, frames);
    pitched.pitch = 12;
    pitched.stretch = 2.0;
    pitched.normalize = true;
    pitched.gain_db = -6.020_6;
    pitched.fade_in = 100;
    pitched.fade_out = 100;
    state.add_slice(pitched, &store).unwrap();
    let rendered = render_slice(&state, &store, &SliceId::new("s1"), sr).unwrap();
    assert_eq!(rendered.frames(), frames * 2);
    assert_eq!(rendered.channels(), 2);
    assert!(!rendered.is_silent());
    // normalize -> 1.0 peak, then -6.0206 dB -> about 0.5.
    assert!(
        (rendered.peak() - 0.5).abs() < 2e-3,
        "peak={}",
        rendered.peak()
    );
    // Linear fades end at zero.
    assert!(rendered.sample(0, 0).abs() < 1e-5);
    assert!(rendered.sample(rendered.frames() - 1, 1).abs() < 1e-5);
    assert_eq!(
        rendered,
        render_slice(&state, &store, &SliceId::new("s1"), sr).unwrap()
    );

    // Reverse is applied to the pitch/stretched waveform.
    let mut base = MadState::new();
    let mut forward_spec = slice_for("s1", media_id, frames);
    forward_spec.pitch = -3;
    forward_spec.stretch = 1.5;
    let mut reverse_spec = forward_spec.clone();
    reverse_spec.reverse = true;
    base.add_slice(forward_spec, &store).unwrap();
    let forward = render_slice(&base, &store, &SliceId::new("s1"), sr).unwrap();
    base.slices[0] = reverse_spec;
    let reversed = render_slice(&base, &store, &SliceId::new("s1"), sr).unwrap();
    assert_eq!(forward.frames(), (frames as f64 * 1.5).round() as usize);
    assert_eq!(reversed.frames(), forward.frames());
    for frame in 0..forward.frames() {
        let other = forward.frames() - 1 - frame;
        for ch in 0..2 {
            assert_eq!(reversed.sample(frame, ch), forward.sample(other, ch));
        }
    }

    // Mono input is duplicated to stereo; >2 channels is averaged.
    let mono = AudioBuffer::from_samples(48_000, 1, vec![0.25; 8]).unwrap();
    let mut mono_store = MediaStore::new();
    let mono_id = import_wav(&mut mono_store, &mono);
    let mut mono_state = MadState::new();
    mono_state
        .add_slice(slice_for("m1", mono_id, mono.frames()), &mono_store)
        .unwrap();
    let mono_out = render_slice(&mono_state, &mono_store, &SliceId::new("m1"), 48_000).unwrap();
    assert_eq!(mono_out.channels(), 2);
    assert_eq!(mono_out.sample(3, 0), 0.25);
    assert_eq!(mono_out.sample(3, 1), 0.25);

    // Source sample rate conversion to project rate.
    let source_24k = AudioBuffer::from_samples(24_000, 2, vec![0.25; 400]).unwrap();
    let mut rate_store = MediaStore::new();
    let rate_id = import_wav(&mut rate_store, &source_24k);
    let mut rate_state = MadState::new();
    rate_state
        .add_slice(slice_for("r1", rate_id, 200), &rate_store)
        .unwrap();
    let resampled = render_slice(&rate_state, &rate_store, &SliceId::new("r1"), 48_000).unwrap();
    assert_eq!(resampled.sample_rate(), 48_000);
    assert_eq!(resampled.frames(), 400);
}

#[test]
fn empty_pattern_is_silent_and_validates_arguments() {
    let state = MadState::new();
    let store = MediaStore::new();
    let rendered = render_pattern(&state, &store, 1, 48_000).unwrap();
    // 120 BPM: 48_000 * 60 / 120 / 4 = 6000 frames per step; 16 steps = 96000.
    assert_eq!(rendered.frames(), 96_000);
    assert_eq!(rendered.channels(), 2);
    assert_eq!(rendered.sample_rate(), 48_000);
    assert!(rendered.is_silent());

    let two_loops = render_pattern(&state, &store, 2, 48_000).unwrap();
    assert_eq!(two_loops.frames(), 192_000);
    assert!(two_loops.is_silent());
    // Empty pattern is also exportable as a silent WAV.
    let path =
        std::env::temp_dir().join(format!("kss-mad-render-silent-{}.wav", std::process::id()));
    export_pattern_wav(&state, &store, &path, 1, 48_000).unwrap();
    let decoded = kss_engine::read_wav_file(&path).unwrap();
    assert_eq!(decoded.frames(), 96_000);
    assert!(decoded.is_silent());
    let _ = std::fs::remove_file(&path);

    assert!(render_pattern(&state, &store, 0, 48_000).is_err());
    assert!(render_pattern(&state, &store, MAD_MAX_LOOPS + 1, 48_000).is_err());
    assert!(render_pattern(&state, &store, 1, 0).is_err());
    let mut bad_bpm = state.clone();
    bad_bpm.pattern.bpm = 19.0;
    assert!(render_pattern(&bad_bpm, &store, 1, 48_000).is_err());
    bad_bpm.pattern.bpm = f64::NAN;
    assert!(render_pattern(&bad_bpm, &store, 1, 48_000).is_err());
}

#[test]
fn render_errors_for_missing_slice_media_and_corrupt_bytes() {
    let sr = 48_000u32;
    let store = MediaStore::new();
    let state = MadState::new();
    let missing = render_slice(&state, &store, &SliceId::new("missing"), sr).unwrap_err();
    assert!(matches!(missing, MadError::SliceNotFound(_)));

    let source = constant_audio(sr, 2, 100, 0.25);
    let mut good_store = MediaStore::new();
    let good_id = import_wav(&mut good_store, &source);
    let mut state_without_media = MadState::new();
    state_without_media
        .slices
        .push(slice_for("s1", good_id, 100));
    let missing_media =
        render_slice(&state_without_media, &store, &SliceId::new("s1"), sr).unwrap_err();
    assert!(matches!(missing_media, MadError::MediaNotFound(_)));

    let mut corrupt_store = MediaStore::new();
    let corrupt_id = corrupt_store
        .import_bytes(
            "corrupt.wav",
            b"not an audio file".to_vec(),
            Some(sr),
            2,
            Some(100),
        )
        .unwrap();
    let mut corrupt_state = MadState::new();
    corrupt_state.slices.push(slice_for("c1", corrupt_id, 100));
    assert!(render_slice(&corrupt_state, &corrupt_store, &SliceId::new("c1"), sr).is_err());

    // Invalid project sample rate.
    let mut state = MadState::new();
    state
        .add_slice(slice_for("s1", good_id, 100), &good_store)
        .unwrap();
    assert!(render_slice(&state, &good_store, &SliceId::new("s1"), 0).is_err());

    // Pattern referencing an unknown slice.
    let mut broken_pattern = state.clone();
    broken_pattern.pattern.steps[0] = MadStep {
        on: true,
        slice: Some(SliceId::new("missing")),
        pitch: 0,
        velocity: 100,
    };
    assert!(matches!(
        render_pattern(&broken_pattern, &good_store, 1, sr),
        Err(MadError::SliceNotFound(_))
    ));
}

#[test]
fn pattern_mixes_steps_with_velocity_and_loops() {
    let sr = 48_000u32;
    let source_frames = 12_000usize;
    let source = constant_audio(sr, 1, source_frames, 0.5);
    let mut store = MediaStore::new();
    let media_id = import_wav(&mut store, &source);
    let mut state = MadState::new();
    state
        .add_slice(slice_for("s1", media_id, source_frames), &store)
        .unwrap();
    state.set_bpm(120.0).unwrap();
    state.toggle_step(0, Some(SliceId::new("s1"))).unwrap();
    state.toggle_step(1, Some(SliceId::new("s1"))).unwrap();
    state.set_step_velocity(0, 127).unwrap();
    state.set_step_velocity(1, 64).unwrap();

    let one_loop = render_pattern(&state, &store, 1, sr).unwrap();
    assert_eq!(one_loop.frames(), 96_000);
    // Step 0 at frame 0.
    let solo = 0.5;
    assert!((one_loop.sample(100, 0) - solo).abs() < 1e-5);
    assert_eq!(one_loop.sample(100, 0), one_loop.sample(100, 1));
    // Step 1 at frame 6000 overlaps step 0 with velocity 64/127.
    let expected_sum = solo + solo * 64.0 / 127.0;
    assert!(
        (one_loop.sample(6100, 0) - expected_sum).abs() < 1e-5,
        "got {}",
        one_loop.sample(6100, 0)
    );
    // After step 0 ends at 12000 only step 1 remains until 18000.
    let expected_step1 = solo * 64.0 / 127.0;
    assert!((one_loop.sample(13_000, 0) - expected_step1).abs() < 1e-5);
    assert!(one_loop.frame_range_is_silent(18_000..96_000));

    let two_loops = render_pattern(&state, &store, 2, sr).unwrap();
    assert_eq!(two_loops.frames(), 192_000);
    assert_eq!(
        &two_loops.samples()[0..96_000 * 2],
        &two_loops.samples()[96_000 * 2..]
    );
}

#[test]
fn export_pattern_wav_is_atomic_deterministic_and_reloadable() {
    let sr = 48_000u32;
    let source = stereo_tone(sr, 2400);
    let mut store = MediaStore::new();
    let media_id = import_wav(&mut store, &source);
    let mut state = MadState::new();
    state
        .add_slice(slice_for("s1", media_id, source.frames()), &store)
        .unwrap();
    state.toggle_step(0, Some(SliceId::new("s1"))).unwrap();
    state.set_step_pitch(0, 2).unwrap();

    let path =
        std::env::temp_dir().join(format!("kss-mad-render-export-{}.wav", std::process::id()));
    // Failed export must not touch an existing destination.
    std::fs::write(&path, b"existing-content").unwrap();
    assert!(export_pattern_wav(&state, &store, &path, 0, sr).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"existing-content");

    export_pattern_wav(&state, &store, &path, 2, sr).unwrap();
    let bytes_a = std::fs::read(&path).unwrap();
    assert_eq!(&bytes_a[0..4], b"RIFF");
    assert_eq!(&bytes_a[8..12], b"WAVE");
    let reloaded = decode_wav(&bytes_a).unwrap();
    assert_eq!(reloaded.sample_rate(), sr);
    assert_eq!(reloaded.channels(), 2);
    assert_eq!(reloaded.frames(), 96_000 * 2);
    assert!(!reloaded.is_silent());

    export_pattern_wav(&state, &store, &path, 2, sr).unwrap();
    let bytes_b = std::fs::read(&path).unwrap();
    assert_eq!(bytes_a, bytes_b);
    assert_eq!(reloaded, kss_engine::read_wav_file(&path).unwrap());
    let _ = std::fs::remove_file(&path);
}
