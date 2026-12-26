//! cpal 既定デバイス出力と Null フォールバック。
//!
//! 構成:
//! - 制御スレッド（UI）: [`RealTimeOutput`] のメソッドでコマンドを送るだけ。
//! - ポンプスレッド: [`BlockSource`] を所有し、ブロックをレンダして
//!   リングバッファへ積む。位置・再生状態・ループは共有原子値へ公開する。
//! - 出力コールバック（cpal）: リングから読むだけ。ロックも割当もしない。
//!   デバイス不在・生成失敗時は Null スレッドが同じ速さでリングを消費する。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use kss_core::SamplePos;

use crate::live::LiveHandle;
use crate::ring::SpscRing;
use crate::source::BlockSource;

/// 既定の出力形式（エンジンの標準形式）。
pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;
/// 既定の出力チャンネル数。
pub const DEFAULT_CHANNELS: u16 = 2;

const BLOCK_FRAMES: usize = 1024;
const RING_SAMPLES: usize = 32_768;
const CALLBACK_FRAMES: usize = 4_096;

/// 出力の種別。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputKind {
    /// cpal の既定出力デバイス。
    Cpal {
        /// デバイス名。
        device_name: String,
    },
    /// デバイスなし代替（リングを実時間で消費するが音は出ない）。
    Null {
        /// フォールバックした理由（明示指定の場合は `None`）。
        reason: Option<String>,
    },
}

impl OutputKind {
    /// 表示用ラベル。
    pub fn label(&self) -> String {
        match self {
            OutputKind::Cpal { device_name } => format!("cpal:{device_name}"),
            OutputKind::Null { reason } => match reason {
                Some(r) => format!("null({r})"),
                None => "null".to_string(),
            },
        }
    }

    /// Null フォールバックか。
    pub fn is_null(&self) -> bool {
        matches!(self, OutputKind::Null { .. })
    }
}

/// 共有トランスポートのスナップショット（ポンプが公開する現在状態）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputSnapshot {
    /// 現在位置（サンプル。ループなし時はリング蓄積分を差し引いた聴取位置相当）。
    pub position: SamplePos,
    /// 再生中か。
    pub playing: bool,
    /// ループ範囲。
    pub loop_range: Option<(SamplePos, SamplePos)>,
    /// 出力サンプルレート。
    pub sample_rate: u32,
    /// 出力チャンネル数。
    pub channels: u16,
    /// 音源が接続されているか。
    pub has_source: bool,
    /// エラーが発生したか（コールバック／レンダ失敗）。
    pub has_error: bool,
}

#[derive(Debug)]
struct Shared {
    position: AtomicI64,
    playing: AtomicBool,
    loop_start: AtomicI64,
    loop_end: AtomicI64,
    has_loop: AtomicBool,
    sample_rate: AtomicU32,
    channels: AtomicU32,
    has_source: AtomicBool,
    has_error: AtomicBool,
    shutdown: AtomicBool,
    /// リングフラッシュ（不連続）の世代番号。コールバックが変化を検知して
    /// 短いフェードインを適用し、クリックを抑える。
    reset_epoch: AtomicU32,
}

impl Shared {
    fn new() -> Self {
        Self {
            position: AtomicI64::new(0),
            playing: AtomicBool::new(false),
            loop_start: AtomicI64::new(0),
            loop_end: AtomicI64::new(0),
            has_loop: AtomicBool::new(false),
            sample_rate: AtomicU32::new(DEFAULT_SAMPLE_RATE),
            channels: AtomicU32::new(DEFAULT_CHANNELS as u32),
            has_source: AtomicBool::new(false),
            has_error: AtomicBool::new(false),
            shutdown: AtomicBool::new(false),
            reset_epoch: AtomicU32::new(0),
        }
    }

    fn publish(&self, source: &dyn BlockSource) {
        self.position
            .store(source.position().get(), Ordering::Release);
        self.playing.store(source.is_playing(), Ordering::Release);
        match source.loop_range() {
            Some((start, end)) => {
                self.loop_start.store(start.get(), Ordering::Relaxed);
                self.loop_end.store(end.get(), Ordering::Relaxed);
                self.has_loop.store(true, Ordering::Release);
            }
            None => self.has_loop.store(false, Ordering::Release),
        }
        self.sample_rate
            .store(source.sample_rate(), Ordering::Relaxed);
        self.channels
            .store(source.channels() as u32, Ordering::Relaxed);
        self.has_source.store(true, Ordering::Release);
    }

    /// フラッシュによる不連続をコールバックへ通知する。
    fn bump_reset_epoch(&self) {
        self.reset_epoch.fetch_add(1, Ordering::Release);
    }

    fn flush_and_bump(&self, ring: &SpscRing) {
        ring.flush();
        self.bump_reset_epoch();
    }

    fn publish_cleared(&self) {
        self.playing.store(false, Ordering::Release);
        self.has_loop.store(false, Ordering::Release);
        self.has_source.store(false, Ordering::Release);
    }

    fn snapshot(&self) -> OutputSnapshot {
        let loop_range = if self.has_loop.load(Ordering::Acquire) {
            Some((
                SamplePos(self.loop_start.load(Ordering::Relaxed)),
                SamplePos(self.loop_end.load(Ordering::Relaxed)),
            ))
        } else {
            None
        };
        OutputSnapshot {
            position: SamplePos(self.position.load(Ordering::Acquire)),
            playing: self.playing.load(Ordering::Acquire),
            loop_range,
            sample_rate: self.sample_rate.load(Ordering::Acquire),
            channels: self.channels.load(Ordering::Acquire) as u16,
            has_source: self.has_source.load(Ordering::Acquire),
            has_error: self.has_error.load(Ordering::Acquire),
        }
    }
}

enum Command {
    SetSource(Box<dyn BlockSource>),
    ClearSource,
    Play,
    Stop,
    Seek(SamplePos),
    SetLoop(Option<(SamplePos, SamplePos)>),
    Shutdown,
}

/// ポンプの公開状態。ループなし時はリング蓄積分を差し引き、
/// 聴取位置相当の位置を公開する（レンダ先行による表示のずれをなくす）。
fn publish_pump_state(shared: &Shared, ring: &SpscRing, src: &dyn BlockSource) {
    shared.publish(src);
    if src.loop_range().is_none() && src.channels() > 0 {
        let buffered_frames = ring.buffered() / src.channels() as usize;
        let audible = src.position().get().saturating_sub(buffered_frames as i64);
        shared.position.store(audible, Ordering::Release);
    }
}

/// フェードアウト完了後に実行する保留中の遷移。
enum PendingAction {
    Stop,
    Seek(SamplePos),
    SetSource(Box<dyn BlockSource>),
    Clear,
}

/// 保留中の遷移を実行する（フェードアウト完了時、または即時実行時）。
///
/// - Stop: 旧音源のフェードアウト末尾がリングに残るようフラッシュしない。
/// - Seek/SetSource/Clear: リングをフラッシュして即時性を保ち、
///   ポンプ側フェードイン＋コールバック側フェードインでクリックを抑える。
fn execute_pending(
    action: PendingAction,
    source: &mut Option<Box<dyn BlockSource>>,
    ring: &SpscRing,
    shared: &Shared,
    fader: &mut crate::fade::Fader,
) {
    use crate::fade::FADE_IN_FRAMES;
    match action {
        PendingAction::Stop => {
            if let Some(src) = source {
                src.stop();
                shared.publish(src);
            }
        }
        PendingAction::Seek(pos) => {
            if let Some(src) = source {
                src.seek(pos);
                shared.flush_and_bump(ring);
                fader.snap_to(0.0);
                fader.fade_in(FADE_IN_FRAMES);
                shared.publish(src);
            }
        }
        PendingAction::SetSource(new_source) => {
            let was_playing = source.as_ref().is_some_and(|s| s.is_playing());
            *source = Some(new_source);
            if let Some(src) = source {
                if was_playing && !src.is_playing() {
                    src.play();
                }
                shared.flush_and_bump(ring);
                fader.snap_to(0.0);
                if src.is_playing() {
                    fader.fade_in(FADE_IN_FRAMES);
                }
                shared.publish(src);
            }
        }
        PendingAction::Clear => {
            *source = None;
            shared.flush_and_bump(ring);
            fader.snap_to(0.0);
            shared.publish_cleared();
        }
    }
}

enum RenderOutcome {
    Idle,
    /// ブロックをレンダしてリングへ積んだ。`fade_out_finished` は
    /// フェードアウトがこのブロックで完了したことを示す。
    Rendered {
        fade_out_finished: bool,
        reached_end: bool,
    },
    Error,
}

fn pump_loop(rx: Receiver<Command>, ring: Arc<SpscRing>, shared: Arc<Shared>) {
    use crate::fade::{
        FADE_IN_FRAMES, FADE_OUT_FRAMES, Fader, LOOP_FADE_FRAMES, apply_loop_boundary_fade,
    };
    let mut source: Option<Box<dyn BlockSource>> = None;
    let mut scratch = vec![0.0f32; BLOCK_FRAMES * 2];
    let mut fader = Fader::new();
    let mut pending: Option<PendingAction> = None;
    // 現在再生中（聞こえている）かどうか。遷移はフェードアウトを挟む。
    let audible = |source: &Option<Box<dyn BlockSource>>, fader: &Fader| -> bool {
        fader.gain() > 0.0
            && source
                .as_ref()
                .is_some_and(|s| s.is_playing() || s.needs_render())
    };
    'outer: loop {
        let mut shutdown = false;
        while let Ok(cmd) = rx.try_recv() {
            match cmd {
                Command::SetSource(new_source) => {
                    if audible(&source, &fader) {
                        if !fader.is_fading() {
                            fader.fade_out(FADE_OUT_FRAMES);
                        }
                        pending = Some(PendingAction::SetSource(new_source));
                    } else {
                        pending = None;
                        execute_pending(
                            PendingAction::SetSource(new_source),
                            &mut source,
                            &ring,
                            &shared,
                            &mut fader,
                        );
                    }
                }
                Command::ClearSource => {
                    if audible(&source, &fader) {
                        if !fader.is_fading() {
                            fader.fade_out(FADE_OUT_FRAMES);
                        }
                        pending = Some(PendingAction::Clear);
                    } else {
                        pending = None;
                        execute_pending(
                            PendingAction::Clear,
                            &mut source,
                            &ring,
                            &shared,
                            &mut fader,
                        );
                    }
                }
                Command::Play => {
                    pending = None;
                    if let Some(src) = &mut source {
                        src.play();
                        if fader.gain() < 1.0 {
                            fader.fade_in(FADE_IN_FRAMES);
                        }
                        shared.publish(src);
                    }
                }
                Command::Stop => {
                    if audible(&source, &fader) {
                        if !fader.is_fading() {
                            fader.fade_out(FADE_OUT_FRAMES);
                        }
                        pending = Some(PendingAction::Stop);
                    } else {
                        pending = None;
                        if let Some(src) = &mut source {
                            src.stop();
                            shared.publish(src);
                        }
                    }
                }
                Command::Seek(pos) => {
                    if audible(&source, &fader) {
                        if !fader.is_fading() {
                            fader.fade_out(FADE_OUT_FRAMES);
                        }
                        pending = Some(PendingAction::Seek(pos));
                    } else {
                        pending = None;
                        execute_pending(
                            PendingAction::Seek(pos),
                            &mut source,
                            &ring,
                            &shared,
                            &mut fader,
                        );
                    }
                }
                Command::SetLoop(range) => {
                    if let Some(src) = &mut source {
                        if src.set_loop(range).is_err() {
                            shared.has_error.store(true, Ordering::Release);
                        } else {
                            shared.publish(src);
                        }
                    }
                }
                Command::Shutdown => {
                    shutdown = true;
                    break;
                }
            }
        }
        if shutdown {
            break 'outer;
        }
        // フェードアウトが既に完了している保留遷移（ゲイン 0 等）を実行する。
        if !fader.is_fading()
            && fader.gain() <= 0.0
            && let Some(action) = pending.take()
        {
            execute_pending(action, &mut source, &ring, &shared, &mut fader);
        }
        let outcome = {
            match &mut source {
                Some(src) if src.needs_render() => {
                    let channels = src.channels() as usize;
                    {
                        let writable_frames = ring.writable().checked_div(channels).unwrap_or(0);
                        if writable_frames == 0 {
                            RenderOutcome::Idle
                        } else {
                            let frames = writable_frames.min(BLOCK_FRAMES);
                            let pos_before = src.position();
                            let loop_before = src.loop_range();
                            let slice = &mut scratch[..frames * channels];
                            match src.process_block(slice, frames) {
                                Ok(()) => {
                                    if let Some((_, loop_end)) = loop_before {
                                        let pos_after = src.position().get();
                                        if pos_after < pos_before.get() {
                                            let boundary = (loop_end.get() - pos_before.get())
                                                .clamp(0, frames as i64)
                                                as usize;
                                            apply_loop_boundary_fade(
                                                slice,
                                                channels,
                                                boundary,
                                                LOOP_FADE_FRAMES,
                                            );
                                        }
                                    }
                                    let was_fading_out = fader.is_fading() && fader.target() == 0.0;
                                    fader.process(slice, channels);
                                    ring.push(slice);
                                    let fade_out_finished = was_fading_out && !fader.is_fading();
                                    let total = src.total_samples();
                                    let reached_end = loop_before.is_none()
                                        && total > 0
                                        && src.is_playing()
                                        && src.position().get() >= total;
                                    RenderOutcome::Rendered {
                                        fade_out_finished,
                                        reached_end,
                                    }
                                }
                                Err(_) => {
                                    shared.has_error.store(true, Ordering::Release);
                                    src.stop();
                                    RenderOutcome::Error
                                }
                            }
                        }
                    }
                }
                _ => RenderOutcome::Idle,
            }
        };
        match outcome {
            RenderOutcome::Idle => std::thread::sleep(Duration::from_millis(1)),
            RenderOutcome::Rendered {
                fade_out_finished,
                reached_end,
            } => {
                let mut executed = false;
                if fade_out_finished {
                    if let Some(action) = pending.take() {
                        execute_pending(action, &mut source, &ring, &shared, &mut fader);
                        executed = true;
                    }
                } else if reached_end && pending.is_none() {
                    // 終端到達: フェードアウトしてから停止する（フラッシュなし）。
                    fader.fade_out(FADE_OUT_FRAMES);
                    pending = Some(PendingAction::Stop);
                }
                // 実行直後は execute_pending の公開状態（停止位置・シーク先）を
                // そのまま使う。聴取位置補正で上書きすると停止位置がずれる。
                if !executed && let Some(src) = &source {
                    publish_pump_state(&shared, &ring, src);
                }
            }
            RenderOutcome::Error => {
                pending = None;
                shared.flush_and_bump(&ring);
                fader.snap_to(0.0);
                if let Some(src) = &source {
                    publish_pump_state(&shared, &ring, src);
                }
            }
        }
    }
}

/// コールバック側の不連続検知フェードイン状態。
///
/// フラッシュ世代番号の変化（シーク・差し替え・コールバック開始）で
/// 短いランプを開始する。状態は固定長のみで、ロック・割当なし。
struct CallbackFade {
    epoch: u32,
    remaining: u32,
}

impl CallbackFade {
    fn new() -> Self {
        Self {
            epoch: u32::MAX,
            remaining: 0,
        }
    }

    fn gain_for_frame(&mut self, shared: &Shared) -> f32 {
        use crate::fade::CALLBACK_FADE_FRAMES;
        let epoch = shared.reset_epoch.load(Ordering::Acquire);
        if epoch != self.epoch {
            self.epoch = epoch;
            self.remaining = CALLBACK_FADE_FRAMES;
        }
        if self.remaining > 0 {
            self.remaining -= 1;
            1.0 - self.remaining as f32 / CALLBACK_FADE_FRAMES as f32
        } else {
            1.0
        }
    }
}

fn null_loop(ring: Arc<SpscRing>, shared: Arc<Shared>) {
    let mut scratch = vec![0.0f32; 512 * 2];
    let mut fade = CallbackFade::new();
    while !shared.shutdown.load(Ordering::Acquire) {
        let channels = shared.channels.load(Ordering::Acquire).max(1) as usize;
        let sr = shared.sample_rate.load(Ordering::Acquire).max(1);
        let frames = scratch.len() / 2;
        let n = ring.pop(&mut scratch[..frames * channels.min(2)]);
        // コールバック側フェードインと同等のランプを適用してから破棄する
        // （Null フォールバックでも経路が一致する）。
        for frame in 0..frames {
            let gain = fade.gain_for_frame(&shared);
            if gain != 1.0 {
                let base = frame * channels.min(2);
                let end = (base + channels.min(2)).min(n);
                if base < end {
                    for s in &mut scratch[base..end] {
                        *s *= gain;
                    }
                }
            }
        }
        let micros = (frames as u64 * 1_000_000 / sr as u64).max(1);
        std::thread::sleep(Duration::from_micros(micros));
    }
}

/// 実時間出力ハンドル。
pub struct RealTimeOutput {
    kind: OutputKind,
    shared: Arc<Shared>,
    #[allow(dead_code)]
    ring: Arc<SpscRing>,
    cmd: Sender<Command>,
    pump: Option<JoinHandle<()>>,
    null_thread: Option<JoinHandle<()>>,
    stream: Option<cpal::Stream>,
    /// ライブ試聴（画面鍵盤・MIDI）の制御ハンドル。
    /// 音源を差し替えてもキューは継続し、次に接続する音源へ届く。
    live: LiveHandle,
}

impl std::fmt::Debug for RealTimeOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RealTimeOutput")
            .field("kind", &self.kind)
            .field("snapshot", &self.shared.snapshot())
            .finish_non_exhaustive()
    }
}

impl RealTimeOutput {
    /// 既定デバイスで開く。失敗したら Null へフォールバックする（常に成功）。
    ///
    /// 環境変数 `KSS_AUDIO_OUTPUT` が `null` の場合は最初から Null、
    /// `cpal` の場合は失敗しても Null へ倒れる。
    pub fn try_new_default() -> Self {
        let env = std::env::var("KSS_AUDIO_OUTPUT").unwrap_or_default();
        if env.eq_ignore_ascii_case("null") {
            return Self::new_null_with_reason(Some("KSS_AUDIO_OUTPUT=null".into()));
        }
        match Self::new_cpal() {
            Ok(out) => out,
            Err(e) => Self::new_null_with_reason(Some(e)),
        }
    }

    /// 明示指定の Null 出力（CI・ヘッドレス・テスト用）。
    pub fn new_null() -> Self {
        Self::new_null_with_reason(None)
    }

    fn new_null_with_reason(reason: Option<String>) -> Self {
        let (shared, ring, cmd, pump) = Self::spawn_pump();
        let null_thread = {
            let ring = Arc::clone(&ring);
            let shared = Arc::clone(&shared);
            std::thread::spawn(move || null_loop(ring, shared))
        };
        Self {
            kind: OutputKind::Null { reason },
            shared,
            ring,
            cmd,
            pump: Some(pump),
            null_thread: Some(null_thread),
            stream: None,
            live: LiveHandle::new(),
        }
    }

    /// cpal の既定出力デバイスで開く（失敗時は理由文字列を返す）。
    pub fn new_cpal() -> Result<Self, String> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| "no default output device".to_string())?;
        let device_name = device
            .id()
            .map(|id| id.to_string())
            .unwrap_or_else(|_| "<unknown device>".to_string());
        let supported = device
            .default_output_config()
            .map_err(|e| format!("default output config unavailable: {e}"))?;
        let config = cpal::StreamConfig {
            channels: DEFAULT_CHANNELS,
            sample_rate: DEFAULT_SAMPLE_RATE,
            buffer_size: cpal::BufferSize::Default,
        };
        let (shared, ring, cmd, pump) = Self::spawn_pump();
        let stream =
            build_stream_for_format(&device, supported.sample_format(), config, &ring, &shared)
                .map_err(|e| format!("cpal output stream unavailable: {e}"))?;
        stream
            .play()
            .map_err(|e| format!("cpal output stream start failed: {e}"))?;
        Ok(Self {
            kind: OutputKind::Cpal { device_name },
            shared,
            ring,
            cmd,
            pump: Some(pump),
            null_thread: None,
            stream: Some(stream),
            live: LiveHandle::new(),
        })
    }

    fn spawn_pump() -> (Arc<Shared>, Arc<SpscRing>, Sender<Command>, JoinHandle<()>) {
        let shared = Arc::new(Shared::new());
        let ring = Arc::new(SpscRing::new(RING_SAMPLES));
        let (tx, rx) = channel::<Command>();
        let pump = {
            let ring = Arc::clone(&ring);
            let shared = Arc::clone(&shared);
            std::thread::spawn(move || pump_loop(rx, ring, shared))
        };
        (shared, ring, tx, pump)
    }

    /// 出力の種別。
    pub fn kind(&self) -> &OutputKind {
        &self.kind
    }

    /// 現在状態のスナップショット。
    pub fn snapshot(&self) -> OutputSnapshot {
        self.shared.snapshot()
    }

    /// 現在位置。
    pub fn position(&self) -> SamplePos {
        self.shared.snapshot().position
    }

    /// 再生中か。
    pub fn is_playing(&self) -> bool {
        self.shared.snapshot().playing
    }

    fn send(&self, cmd: Command) {
        if self.cmd.send(cmd).is_err() {
            self.shared.has_error.store(true, Ordering::Release);
        }
    }

    /// 音源を接続する（リングはフラッシュされ、新音源の位置から鳴る）。
    pub fn set_source(&self, source: Box<dyn BlockSource>) {
        self.send(Command::SetSource(source));
    }

    /// 音源を取り外す（再生も停止する）。
    pub fn clear_source(&self) {
        self.send(Command::ClearSource);
    }

    /// 再生を開始する。
    pub fn play(&self) {
        self.send(Command::Play);
    }

    /// 停止する（位置は保持）。
    pub fn stop(&self) {
        self.send(Command::Stop);
    }

    /// 停止し、ポンプが停止状態を公開するまで待つ（コマンド応答の同期用）。
    pub fn stop_and_wait(&self, timeout: Duration) {
        self.stop();
        let start = std::time::Instant::now();
        while self.snapshot().playing && start.elapsed() < timeout {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// シークする（リングの残響は消える）。
    pub fn seek(&self, position: SamplePos) {
        self.send(Command::Seek(position));
    }

    /// ループ範囲を設定する。
    pub fn set_loop(&self, range: Option<(SamplePos, SamplePos)>) {
        self.send(Command::SetLoop(range));
    }

    /// ライブ試聴ハンドル（画面鍵盤・外部 MIDI 共通の投入口）。
    pub fn live_handle(&self) -> LiveHandle {
        self.live.clone()
    }

    /// ライブ試聴ノートオン。試聴音源が接続されていない場合は
    /// キューに残り、次に接続するライブ音源で発音される。
    pub fn live_note_on(&self, note: u8, velocity: u8) -> bool {
        self.live.note_on(note, velocity, 0)
    }

    /// ライブ試聴ノートオフ。
    pub fn live_note_off(&self, note: u8) -> bool {
        self.live.note_off(note, 0)
    }

    /// ライブバス音量を dB で設定する。
    pub fn set_live_gain_db(&self, gain_db: f64) -> bool {
        self.live.set_master_gain_db(gain_db)
    }
}

impl Drop for RealTimeOutput {
    fn drop(&mut self) {
        let _ = self.cmd.send(Command::Shutdown);
        if let Some(pump) = self.pump.take() {
            let _ = pump.join();
        }
        self.shared.shutdown.store(true, Ordering::Release);
        if let Some(handle) = self.null_thread.take() {
            let _ = handle.join();
        }
        self.stream.take();
    }
}

fn build_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    ring: &Arc<SpscRing>,
    shared: &Arc<Shared>,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample + FromSample<f32>,
{
    let dev_channels = config.channels as usize;
    let ring_cb = Arc::clone(ring);
    let shared_cb = Arc::clone(shared);
    let err_shared = Arc::clone(shared);
    // コールバックで再利用するスクラッチ（割当は構築時のみ）。
    let mut scratch = vec![0.0f32; CALLBACK_FRAMES * 2];
    let mut callback_fade = CallbackFade::new();
    device.build_output_stream(
        config,
        move |data: &mut [T], _info: &cpal::OutputCallbackInfo| {
            fill_frames(
                data,
                dev_channels,
                &ring_cb,
                &shared_cb,
                &mut scratch,
                &mut callback_fade,
            );
        },
        move |_err| {
            err_shared.has_error.store(true, Ordering::Release);
        },
        None,
    )
}

fn fill_frames<T>(
    data: &mut [T],
    dev_channels: usize,
    ring: &SpscRing,
    shared: &Shared,
    scratch: &mut [f32],
    fade: &mut CallbackFade,
) where
    T: SizedSample + FromSample<f32>,
{
    if dev_channels == 0 || data.is_empty() {
        return;
    }
    let src_channels = (shared.channels.load(Ordering::Acquire) as usize).clamp(1, 2);
    let frames = data.len() / dev_channels;
    let chunk_frames = (scratch.len() / src_channels).max(1);
    let mut frame = 0usize;
    while frame < frames {
        let take = chunk_frames.min(frames - frame);
        let slice = &mut scratch[..take * src_channels];
        let read = ring.pop(slice);
        slice[read..].fill(0.0);
        for f in 0..take {
            let gain = fade.gain_for_frame(shared);
            let base = f * src_channels;
            let (l, r) = if src_channels == 1 {
                (slice[base] * gain, slice[base] * gain)
            } else {
                (slice[base] * gain, slice[base + 1] * gain)
            };
            let out_base = (frame + f) * dev_channels;
            for d in 0..dev_channels {
                let v = if dev_channels == 1 {
                    (l + r) * 0.5
                } else if d == 0 {
                    l
                } else if d == 1 {
                    r
                } else {
                    0.0
                };
                data[out_base + d] = T::from_sample(v);
            }
        }
        frame += take;
    }
}

/// `cpal` のサンプル形式から対応する型でストリームを構築する。
fn build_stream_for_format(
    device: &cpal::Device,
    format: cpal::SampleFormat,
    config: cpal::StreamConfig,
    ring: &Arc<SpscRing>,
    shared: &Arc<Shared>,
) -> Result<cpal::Stream, String> {
    let built = match format {
        cpal::SampleFormat::F32 => build_stream::<f32>(device, config, ring, shared),
        cpal::SampleFormat::F64 => build_stream::<f64>(device, config, ring, shared),
        cpal::SampleFormat::I8 => build_stream::<i8>(device, config, ring, shared),
        cpal::SampleFormat::I16 => build_stream::<i16>(device, config, ring, shared),
        cpal::SampleFormat::I32 => build_stream::<i32>(device, config, ring, shared),
        cpal::SampleFormat::I64 => build_stream::<i64>(device, config, ring, shared),
        cpal::SampleFormat::U8 => build_stream::<u8>(device, config, ring, shared),
        cpal::SampleFormat::U16 => build_stream::<u16>(device, config, ring, shared),
        cpal::SampleFormat::U32 => build_stream::<u32>(device, config, ring, shared),
        cpal::SampleFormat::U64 => build_stream::<u64>(device, config, ring, shared),
        cpal::SampleFormat::I24 => build_stream::<cpal::I24>(device, config, ring, shared),
        other => return Err(format!("unsupported sample format {other}")),
    };
    built.map_err(|e| e.to_string())
}

#[cfg(test)]
mod callback_tests {
    use super::*;

    #[test]
    fn callback_fades_in_after_reset_epoch() {
        let shared = Arc::new(Shared::new());
        let ring = SpscRing::new(4096);
        ring.push(&[1.0f32; 512]);
        let mut scratch = vec![0.0f32; 512];
        let mut fade = CallbackFade::new();
        let mut data = vec![0.0f32; 256];
        fill_frames(&mut data, 2, &ring, &shared, &mut scratch, &mut fade);
        assert!(data[0].abs() < 0.05, "first frame faded in: {}", data[0]);
        assert!((data[data.len() - 2] - 1.0).abs() < 1e-6);

        // フラッシュ（不連続）後も先頭が小さいこと。
        shared.bump_reset_epoch();
        ring.push(&[1.0f32; 512]);
        let mut data2 = vec![0.0f32; 256];
        fill_frames(&mut data2, 2, &ring, &shared, &mut scratch, &mut fade);
        assert!(data2[0].abs() < 0.05, "after flush faded in: {}", data2[0]);
        assert!((data2[data2.len() - 2] - 1.0).abs() < 1e-6);
    }
}
