//! DAW 拡張コンテナの統合テスト:
//! ピアノロール MIDI 編集 Undo/Redo、プラグイン状態保存／復元、レイテンシ／PDC、
//! ビット低減 FX の決定論的ゴールデン。

use kss_container_api::{Container, HostContext, Selection, Settings, ThemeRef, TransportSnapshot};
use kss_container_daw::{
    BitReducer, BitReductionParams, DawContainer, DawState, PianoRollViewport, PluginHost,
    apply_bit_reduction,
};
use kss_core::{SamplePos, TickPos};
use kss_engine::{AudioBuffer, encode_wav_pcm16, reference_tone};

fn in_process_host() -> PluginHost {
    PluginHost::in_process()
}

fn golden_input() -> Vec<f32> {
    vec![0.0, 0.1, 0.2, 0.3, 0.5, -0.1, -0.2, -0.75]
}

#[test]
fn piano_roll_edit_is_command_undoable() {
    let mut daw = DawState::with_plugin_host(in_process_host());
    let clip = daw.ensure_midi_clip().unwrap();
    assert_eq!(daw.selected_clip(), Some(clip));
    assert_eq!(daw.notes().len(), 0);

    let n1 = daw.add_note(TickPos(0), 240, 60, 100).unwrap();
    let n2 = daw.add_note(TickPos(480), 240, 64, 90).unwrap();
    assert_eq!(daw.notes().len(), 2);
    assert_eq!(daw.selected_note(), Some(n2));

    // 移動・リサイズ・ベロシティ変更。
    daw.move_note(n1, TickPos(120), 67).unwrap();
    daw.resize_note(n1, 480).unwrap();
    daw.set_velocity(n1, 110).unwrap();
    let moved = daw.note(n1).unwrap();
    assert_eq!(moved.start_tick, TickPos(120));
    assert_eq!(moved.pitch, 67);
    assert_eq!(moved.length_ticks, 480);
    assert_eq!(moved.velocity, 110);

    // 削除 → Undo で復元 → Redo で再削除。
    daw.select_note(Some(n1)).unwrap();
    daw.delete_selected_note().unwrap();
    assert_eq!(daw.notes().len(), 1);
    assert_eq!(daw.selected_note(), None);
    daw.undo().unwrap();
    assert_eq!(daw.notes().len(), 2);
    let restored = daw.note(n1).unwrap();
    assert_eq!(restored.pitch, 67);
    assert_eq!(restored.length_ticks, 480);
    daw.redo().unwrap();
    assert_eq!(daw.notes().len(), 1);

    // Undo を重ねて全編集を戻す（ベロシティ→リサイズ→移動→追加）。
    daw.undo().unwrap(); // delete undone
    daw.undo().unwrap(); // velocity
    assert_eq!(daw.note(n1).unwrap().velocity, 100);
    daw.undo().unwrap(); // resize
    assert_eq!(daw.note(n1).unwrap().length_ticks, 240);
    daw.undo().unwrap(); // move
    let original = daw.note(n1).unwrap();
    assert_eq!(original.start_tick, TickPos(0));
    assert_eq!(original.pitch, 60);

    // Redo で最後まで再適用できる。
    for _ in 0..4 {
        daw.redo().unwrap();
    }
    assert_eq!(daw.notes().len(), 1);
    assert!(daw.note(n1).is_none());

    // 不正入力は状態を変えない。
    let rev = daw.document().revision();
    assert!(daw.add_note(TickPos(0), 0, 60, 100).is_err());
    assert!(daw.add_note(TickPos(0), 240, 60, 0).is_err());
    assert!(daw.move_note(n1, TickPos(0), 60).is_err()); // 削除済み
    assert_eq!(daw.document().revision(), rev);
}

#[test]
fn piano_roll_layout_maps_ticks_and_pitches() {
    let mut daw = DawState::with_plugin_host(in_process_host());
    let n = daw.add_note(TickPos(480), 480, 60, 100).unwrap();
    let viewport = PianoRollViewport {
        min_tick: 0,
        max_tick: 1920,
        min_pitch: 48,
        max_pitch: 72,
        width: 400.0,
        height: 100.0,
    };
    let rects = daw.layout_notes(&viewport);
    assert_eq!(rects.len(), 1);
    let r = rects[0];
    assert_eq!(r.id, n);
    assert!((r.x - 100.0).abs() < 1e-9);
    assert!((r.width - 100.0).abs() < 1e-9);
    // 25 行（48..=72）のうち音高 60 は上から 12 行目、1 行 = 4px。
    assert!((r.y - 48.0).abs() < 1e-9);
    assert!((r.height - 4.0).abs() < 1e-9);

    // 範囲外のみのノートは描画しない。
    let empty = PianoRollViewport {
        min_pitch: 61,
        max_pitch: 72,
        ..viewport
    };
    assert!(daw.layout_notes(&empty).is_empty());
    let invalid = PianoRollViewport {
        min_tick: 100,
        max_tick: 100,
        ..viewport
    };
    assert!(daw.layout_notes(&invalid).is_empty());
}

#[test]
fn bit_reduction_matches_golden_and_is_block_size_invariant() {
    let params = BitReductionParams {
        bit_depth: 4,
        target_sample_rate: 24_000,
    };
    let buffer = AudioBuffer::from_samples(48_000, 1, golden_input()).unwrap();
    let out = apply_bit_reduction(&buffer, &params).unwrap();
    let expected = [0.0_f32, 0.0, 0.25, 0.25, 0.5, 0.5, -0.25, -0.25];
    assert_eq!(out.samples(), &expected);
    assert_eq!(out.sample_rate(), 48_000);

    // ストリーミング状態がブロック分割に依存しない。
    let mut reducer = BitReducer::new(params, 48_000).unwrap();
    let mut streamed = Vec::new();
    for chunk in golden_input().chunks(3) {
        streamed.extend(reducer.process_block(chunk, 1).unwrap());
    }
    assert_eq!(streamed, expected);
    let mut whole = BitReducer::new(params, 48_000).unwrap();
    assert_eq!(whole.process_block(&golden_input(), 1).unwrap(), expected);
    let mut single = BitReducer::new(params, 48_000).unwrap();
    let mut one_by_one = Vec::new();
    for s in golden_input() {
        one_by_one.extend(single.process_block(&[s], 1).unwrap());
    }
    assert_eq!(one_by_one, expected);

    // サンプルレート 1/3: 3 フレーム保持（ステレオでも同じ保持パターン）。
    let params3 = BitReductionParams {
        bit_depth: 24,
        target_sample_rate: 16_000,
    };
    let stereo = AudioBuffer::from_samples(
        48_000,
        2,
        vec![
            0.1, -0.1, 0.2, -0.2, 0.3, -0.3, 0.4, 0.4, 0.5, 0.5, 0.6, 0.6,
        ],
    )
    .unwrap();
    let held = apply_bit_reduction(&stereo, &params3).unwrap();
    assert_eq!(held.channels(), 2);
    // 2 チャンネルとも frame 0, 1, 2 は元 frame 0 の値を保持し、frame 3 で更新。
    for frame in 0..3 {
        assert!((held.sample(frame, 0) - 0.1).abs() < 1e-6);
        assert!((held.sample(frame, 1) + 0.1).abs() < 1e-6);
    }
    assert!((held.sample(3, 0) - 0.4).abs() < 1e-6);
    assert!((held.sample(5, 0) - 0.4).abs() < 1e-6);

    // ゴールデン WAV バイト列の SHA-256（プラットフォーム間で固定）。
    let wav = encode_wav_pcm16(&out);
    let sha = kss_core::hash::to_hex(&kss_core::hash::sha256(&wav));
    assert_eq!(
        sha, "4c594a97c9dca22bfd0302b6ead196aad2354ee06f245e1bd5b108295271da57",
        "bit reduction golden WAV changed"
    );

    // 1 bit / 32 bit の境界、不正パラメータ。
    assert!(
        BitReductionParams {
            bit_depth: 0,
            target_sample_rate: 48_000,
        }
        .validate(48_000)
        .is_err()
    );
    assert!(
        BitReductionParams {
            bit_depth: 33,
            target_sample_rate: 48_000,
        }
        .validate(48_000)
        .is_err()
    );
    assert!(
        BitReductionParams {
            bit_depth: 8,
            target_sample_rate: 96_000,
        }
        .validate(48_000)
        .is_err()
    );
    assert!(
        BitReductionParams {
            bit_depth: 8,
            target_sample_rate: 0,
        }
        .validate(48_000)
        .is_err()
    );
    // 1 bit は {-1.0, 0.0} に量子化される。
    let one = apply_bit_reduction(
        &AudioBuffer::from_samples(48_000, 1, vec![0.9, -0.9]).unwrap(),
        &BitReductionParams {
            bit_depth: 1,
            target_sample_rate: 48_000,
        },
    )
    .unwrap();
    assert_eq!(one.samples(), &[0.0, -1.0]);
}

#[test]
fn bit_reduction_in_daw_chain_after_plugins() {
    let mut daw = DawState::with_plugin_host(in_process_host());
    let gain = kss_container_daw::builtin_descriptor("mock.clap.gain").unwrap();
    let id = daw.load_plugin(&gain).unwrap();
    daw.set_plugin_parameter(id, "gain_db", 6.020_599_913_279_624)
        .unwrap();
    daw.set_bit_reduction(Some(BitReductionParams {
        bit_depth: 3,
        target_sample_rate: 24_000,
    }))
    .unwrap();
    let mut samples = golden_input();
    daw.process_audio(&mut samples, 1, 48_000).unwrap();
    // ゲイン 2 倍後の 4 bit 相当（3bit は levels=4）。
    // input 0 -> 0; input 0.2*2=0.4 -> round(1.6)=2/4=0.5; 0.5*2=1.0 -> clamp(3)/4=0.75;
    // -0.2*2=-0.4 -> round(-1.6)=-2/4=-0.5; -0.75*2=-1.5 -> clamp(-4)/4=-1.0.
    let expected = [0.0_f32, 0.0, 0.5, 0.5, 0.75, 0.75, -0.5, -0.5];
    assert_eq!(samples, expected);
    assert_eq!(daw.bit_reduction().unwrap().bit_depth, 3);
    daw.set_bit_reduction(None).unwrap();
    assert!(daw.bit_reduction().is_none());
}

#[test]
fn plugin_state_is_saved_and_restored_across_daw_states() {
    let desc = kss_container_daw::builtin_descriptor("mock.clap.gain").unwrap();
    let mut daw = DawState::with_plugin_host(in_process_host());
    let id = daw.load_plugin(&desc).unwrap();
    daw.set_plugin_parameter(id, "gain_db", -6.020_599_913_279_624)
        .unwrap();
    let mut before = vec![0.5_f32; 32];
    daw.process_audio(&mut before, 1, 48_000).unwrap();
    assert!((before[0] - 0.25).abs() < 1e-4);
    let records = daw.plugin_state_records().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].descriptor.id, "mock.clap.gain");
    assert_eq!(records[0].state.len(), 20);
    assert_eq!(records[0].latency_samples, 0);

    let mut restored = DawState::with_plugin_host(in_process_host());
    restored.restore_plugin_chain(&records).unwrap();
    assert_eq!(restored.plugin_chain().len(), 1);
    let mut after = vec![0.5_f32; 32];
    restored.process_audio(&mut after, 1, 48_000).unwrap();
    assert_eq!(before, after);
}

#[test]
fn daw_latency_report_and_pdc_mix_align_impulse() {
    let desc = kss_container_daw::builtin_descriptor("mock.clap.delay64").unwrap();
    let mut daw = DawState::with_plugin_host(in_process_host());
    // 統合既定のビット低減を外し、純粋な PDC のインパルス整列を検証する。
    daw.set_bit_reduction(None).unwrap();
    let id = daw.load_plugin(&desc).unwrap();
    let summary = daw.latency_summary().unwrap();
    assert_eq!(summary.plugins.len(), 1);
    assert_eq!(summary.plugins[0].plugin, id);
    assert_eq!(summary.plugins[0].latency_samples, 64);
    assert_eq!(summary.total_latency_samples, 64);
    assert_eq!(daw.total_latency_samples().unwrap(), 64);

    let frames = 128usize;
    let mut input = vec![0.0_f32; frames];
    input[0] = 1.0;
    let mix = daw.render_pdc_mix(&input, 1, 48_000, &[]).unwrap();
    assert_eq!(mix.len(), frames);
    // ウェット（64 遅延）と、64 補正されたドライが同じ位置で揃う。
    assert!((mix[64] - 2.0).abs() < 1e-6, "aligned impulse: {}", mix[64]);
    assert_eq!(mix.iter().filter(|&&s| s.abs() > 1e-6).count(), 1);

    // 直列チェーンのレイテンシは合算される。
    let short = kss_container_daw::builtin_descriptor("mock.clap.delay16").unwrap();
    daw.load_plugin(&short).unwrap();
    assert_eq!(daw.total_latency_samples().unwrap(), 80);
}

#[test]
fn daw_container_lifecycle_and_reference_tone_render() {
    let mut container = DawContainer::new();
    assert!(!container.is_initialized());
    container
        .init(&HostContext {
            profile: kss_container_api::ProfileId::Daw,
            settings: Settings::new(),
            selection: Selection::empty(),
            transport: TransportSnapshot::stopped(),
            theme: ThemeRef::DARK,
        })
        .unwrap();
    assert!(container.is_initialized());
    assert_eq!(container.init_count(), 1);
    assert_eq!(container.manifest().id.as_str(), "daw-editor");
    assert!(
        container
            .manifest()
            .panels
            .iter()
            .any(|p| p.panel_id == "daw-piano-roll")
    );
    assert!(
        container
            .manifest()
            .commands
            .iter()
            .any(|c| c.id == "daw.undo")
    );

    // リファレンス音源へビット低減を適用しても決定論的・非破壊。
    let tone = reference_tone(48_000, 2, 4800, 440.0).unwrap();
    let rendered = container
        .state()
        .render_bit_reduced(
            &tone,
            BitReductionParams {
                bit_depth: 8,
                target_sample_rate: 8_000,
            },
        )
        .unwrap();
    let again = container
        .state()
        .render_bit_reduced(
            &tone,
            BitReductionParams {
                bit_depth: 8,
                target_sample_rate: 8_000,
            },
        )
        .unwrap();
    assert_eq!(rendered.samples(), again.samples());
    assert_eq!(tone.sample(0, 0), 0.0);
    assert!(rendered.samples().iter().any(|s| s.abs() > 0.01));
    let _ = (SamplePos::ZERO, encode_wav_pcm16(&rendered));
}
