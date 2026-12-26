//! 音声編集コンテナのエンジン接続テスト。

use kss_audio_editor::{AudioEditorContainer, AudioEditorState};
use kss_container_api::{Container, HostContext, Selection, Settings, ThemeRef, TransportSnapshot};
use kss_core::SamplePos;
use kss_engine::{encode_wav_pcm16, reference_tone};

fn ctx() -> HostContext {
    HostContext {
        profile: kss_container_api::ProfileId::Daw,
        settings: Settings::new(),
        selection: Selection::empty(),
        transport: TransportSnapshot::stopped(),
        theme: ThemeRef::DARK,
    }
}

#[test]
fn demo_tone_loads_region_and_waveform() {
    let mut state = AudioEditorState::with_demo_tone().unwrap();
    let params = state.selected_region_params().expect("region selected");
    assert_eq!(params.length_samples, 48_000);
    assert_eq!(params.start_sample, 0);
    let peaks = state.waveform_peaks(64);
    assert_eq!(peaks.len(), 64);
    assert!(
        peaks.iter().any(|p| p.abs_max() > 0.1),
        "tone must be visible"
    );
    assert!(!state.document().media_store().is_empty());
}

#[test]
fn trim_and_fade_are_undoable_and_non_destructive() {
    let mut state = AudioEditorState::with_demo_tone().unwrap();
    let region = state
        .document()
        .region(state.selected_region().unwrap())
        .unwrap()
        .clone();
    let media_before = match state.document().clip(region.clip_id()).unwrap().kind() {
        kss_core::ClipKind::Audio { media_id } => media_id,
        other => panic!("expected audio clip, got {other:?}"),
    };

    state.apply_trim(4_800, 24_000).unwrap();
    let p = state.selected_region_params().unwrap();
    assert_eq!((p.offset_samples, p.length_samples), (4_800, 24_000));

    state.set_fades(2_400, 1_200).unwrap();
    let p = state.selected_region_params().unwrap();
    assert_eq!((p.fade_in_samples, p.fade_out_samples), (2_400, 1_200));

    // Undo ×2 で元に戻る。Redo で戻せる。
    state.undo().unwrap();
    assert_eq!(state.selected_region_params().unwrap().fade_in_samples, 0);
    state.undo().unwrap();
    let p = state.selected_region_params().unwrap();
    assert_eq!((p.offset_samples, p.length_samples), (0, 48_000));
    state.redo().unwrap();
    assert_eq!(
        state.selected_region_params().unwrap().offset_samples,
        4_800
    );

    // 原本メディアはハッシュ検証を通る（非破壊）。
    state.document().media_store().verify(media_before).unwrap();
}

#[test]
fn invalid_edits_change_nothing() {
    let mut state = AudioEditorState::with_demo_tone().unwrap();
    let rev = state.document().revision();
    assert!(state.apply_trim(0, 0).is_err());
    assert!(state.apply_trim(47_000, 2_000).is_err()); // ソース範囲外
    assert!(state.set_fades(60_000, 0).is_err());
    assert_eq!(state.document().revision(), rev);
    assert_eq!(
        state.selected_region_params().unwrap().length_samples,
        48_000
    );
}

#[test]
fn playback_advances_and_stop_freezes() {
    let mut state = AudioEditorState::with_demo_tone().unwrap();
    state.play().unwrap();
    let out = state.process_preview(4_800).unwrap();
    assert_eq!(out.len(), 9_600);
    assert!(out.iter().any(|s| *s != 0.0), "preview must be audible");
    assert_eq!(
        state.transport_snapshot().position,
        SamplePos(4_800),
        "engine transport must advance by processed frames"
    );
    assert!(state.transport_snapshot().playing);

    state.stop().unwrap();
    let before = state.transport_snapshot().position;
    let silent = state.process_preview(480).unwrap();
    assert!(silent.iter().all(|s| *s == 0.0));
    assert_eq!(state.transport_snapshot().position, before);
}

#[test]
fn seek_and_loop_wrap_through_engine() {
    let mut state = AudioEditorState::with_demo_tone().unwrap();
    state
        .set_loop(Some((SamplePos(0), SamplePos(4_800))))
        .unwrap();
    state.seek(SamplePos(4_000)).unwrap();
    state.play().unwrap();
    state.process_preview(1_600).unwrap();
    // 4000 + 1600 = 5600 → ループ [0,4800) 内で 800。
    assert_eq!(state.transport_snapshot().position, SamplePos(800));
}

#[test]
fn fades_affect_rendered_preview() {
    let mut plain = AudioEditorState::with_demo_tone().unwrap();
    plain.play().unwrap();
    let plain_out = plain.process_preview(2_400).unwrap();

    let mut faded = AudioEditorState::with_demo_tone().unwrap();
    faded.set_fades(2_400, 0).unwrap();
    faded.play().unwrap();
    let faded_out = faded.process_preview(2_400).unwrap();

    let plain_peak: f32 = plain_out.iter().map(|s| s.abs()).fold(0.0, f32::max);
    let faded_peak_early: f32 = faded_out[..200].iter().map(|s| s.abs()).fold(0.0, f32::max);
    assert!(plain_peak > 0.05);
    assert!(
        faded_peak_early < plain_peak * 0.25,
        "fade-in head must be much quieter: {faded_peak_early} vs {plain_peak}"
    );
}

#[test]
fn wad_loading_from_bytes_and_container_lifecycle() {
    let tone = reference_tone(48_000, 1, 24_000, 220.0).unwrap();
    let bytes = encode_wav_pcm16(&tone);
    let mut state = AudioEditorState::new();
    state.load_wav_bytes("a.wav", &bytes).unwrap();
    assert_eq!(
        state.selected_region_params().unwrap().length_samples,
        24_000
    );

    let mut container = AudioEditorContainer::with_demo_tone().unwrap();
    assert!(!container.is_initialized());
    container.init(&ctx()).unwrap();
    assert!(container.is_initialized());
    assert_eq!(container.init_count(), 1);
    assert_eq!(container.manifest().id.as_str(), "audio-editor");
    assert!(
        container
            .manifest()
            .panels
            .iter()
            .any(|p| p.panel_id == "audio-waveform")
    );
}
