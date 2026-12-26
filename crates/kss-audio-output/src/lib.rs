//! Kernel Sound Studio 実時間オーディオ出力（cpal）。
//!
//! - 既定出力デバイス（Linux: ALSA/PipeWire 経由、Windows: WASAPI）へ
//!   [`kss_engine::Playback`] などの [`BlockSource`] を実時間再生する。
//! - デバイス不在・生成失敗・`KSS_AUDIO_OUTPUT=null` の場合は Null 出力へ
//!   フォールバックし、再生位置・状態の同期はそのまま維持される。
//! - レンダはポンプスレッド、デバイス書込みは cpal コールバックが担い、
//!   コールバック内はロック・割当なし（事前確保リングを読むだけ）。
//!
//! オフライン／バッファ再生（`kss-engine` の `process_block`）の契約は
//! 変更せず、本クレートはその上に実時間駆動を載せる。

pub mod fade;
pub mod live;
pub mod midi_input;
pub mod output;
pub mod ring;
pub mod source;

pub use fade::{
    CALLBACK_FADE_FRAMES, FADE_IN_FRAMES, FADE_OUT_FRAMES, Fader, LOOP_FADE_FRAMES,
    apply_loop_boundary_fade,
};
pub use live::{
    ControlEvent, ControlQueue, LiveAuditionSource, LiveHandle, LiveState, schedule_pattern_events,
};
pub use midi_input::{
    MidiInputSession, MidiInputStatus, midi_bytes_to_event, try_start_midi_input,
};
pub use output::{
    DEFAULT_CHANNELS, DEFAULT_SAMPLE_RATE, OutputKind, OutputSnapshot, RealTimeOutput,
};
pub use ring::SpscRing;
pub use source::BlockSource;

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    use kss_core::SamplePos;
    use kss_engine::{Engine, MidiEvent, MidiEventKind, Playback};

    fn assert_send<T: Send>() {}

    #[test]
    fn playback_is_send_for_pump_thread() {
        assert_send::<Playback>();
        assert_send::<Box<dyn BlockSource>>();
    }

    fn tone_playback(frames: i64) -> Playback {
        let events = vec![
            MidiEvent {
                sample: SamplePos(0),
                kind: MidiEventKind::NoteOn {
                    note: 69,
                    velocity: 100,
                },
            },
            MidiEvent {
                sample: SamplePos(frames),
                kind: MidiEventKind::NoteOff { note: 69 },
            },
        ];
        let engine = Engine::from_midi_events(48_000, 2, events).unwrap();
        Playback::new(engine).unwrap()
    }

    fn wait_until(
        out: &RealTimeOutput,
        timeout: Duration,
        pred: impl Fn(&OutputSnapshot) -> bool,
    ) -> OutputSnapshot {
        let start = Instant::now();
        loop {
            let snap = out.snapshot();
            if pred(&snap) {
                return snap;
            }
            assert!(
                start.elapsed() < timeout,
                "timed out waiting; last snapshot: {snap:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn null_output_plays_seeks_loops_and_stops() {
        let out = RealTimeOutput::new_null();
        assert!(out.kind().is_null());
        out.set_source(Box::new(tone_playback(48_000)));
        out.play();
        let snap = wait_until(&out, Duration::from_secs(5), |s| {
            s.playing && s.position.get() > 0
        });
        assert!(snap.has_source);
        assert_eq!(snap.sample_rate, 48_000);
        assert_eq!(snap.channels, 2);

        out.stop();
        let stopped = wait_until(&out, Duration::from_secs(5), |s| !s.playing);
        let pos_at_stop = stopped.position.get();
        std::thread::sleep(Duration::from_millis(80));
        assert_eq!(
            out.snapshot().position.get(),
            pos_at_stop,
            "stopped position must not advance"
        );

        out.seek(SamplePos(24_000));
        let seeked = wait_until(&out, Duration::from_secs(5), |s| s.position.get() == 24_000);
        assert_eq!(seeked.position, SamplePos(24_000));

        // ループ: 範囲内へ巻き戻ることを観測する。
        out.set_loop(Some((SamplePos(0), SamplePos(4_800))));
        out.seek(SamplePos(0));
        out.play();
        let wrapped = wait_until(&out, Duration::from_secs(5), |s| {
            s.playing && s.position.get() < 4_800 && s.position.get() > 0
        });
        assert!(wrapped.position.get() < 4_800);
        // ループ中も範囲から大きく出ない。
        for _ in 0..20 {
            assert!(out.snapshot().position.get() < 4_800);
            std::thread::sleep(Duration::from_millis(10));
        }
        out.stop();
        out.clear_source();
        let cleared = wait_until(&out, Duration::from_secs(5), |s| !s.has_source);
        assert!(!cleared.has_source);
    }

    #[test]
    fn null_output_auto_stops_at_total_samples() {
        let out = RealTimeOutput::new_null();
        out.set_source(Box::new(tone_playback(2_400)));
        out.play();
        // 2400 サンプル = 50ms at 48k。リング先読み後に自動停止する。
        let snap = wait_until(&out, Duration::from_secs(5), |s| {
            !s.playing && s.position.get() >= 2_400
        });
        assert!(snap.position.get() >= 2_400);
    }

    #[test]
    fn null_output_live_audition_reaches_pump() {
        let out = RealTimeOutput::new_null();
        let handle = out.live_handle();
        out.set_source(handle.audition_source(48_000, 2));
        assert!(out.live_note_on(60, 100));
        let _ = wait_until(&out, Duration::from_secs(5), |_| {
            handle.active_notes().contains(&60)
        });
        assert!(out.live_note_off(60));
        let _ = wait_until(&out, Duration::from_secs(5), |_| {
            !handle.active_notes().contains(&60)
        });
        out.clear_source();
    }

    /// 実機確認用（既定では無効）。スピーカーから音が出る環境で実行する:
    /// `cargo test -p kss-audio-output -- --ignored`
    #[test]
    #[ignore = "requires a real output device and listening check"]
    fn cpal_default_device_plays_tone() {
        let out = RealTimeOutput::new_cpal().expect("cpal default device");
        assert!(!out.kind().is_null());
        out.set_source(Box::new(tone_playback(48_000)));
        out.play();
        let snap = wait_until(&out, Duration::from_secs(5), |s| s.position.get() > 0);
        assert!(snap.position.get() > 0);
        out.stop();
    }
}
