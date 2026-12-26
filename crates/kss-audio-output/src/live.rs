//! リアルタイム試聴（画面鍵盤・外部 MIDI 入力）のロックフリー制御経路。
//!
//! 構成とコールバック安全性の根拠:
//! - 生産者（UI スレッドの画面鍵盤／MIDI 入力スレッド）は
//!   [`LiveHandle`] 経由で事前確保済みの [`ControlQueue`]（`AtomicU64`
//!   スロットのリング）へ CAS でスロットを予約して書き込むだけであり、
//!   ロックもヒープ割当もしない。キュー満杯時は最新イベントを捨てて
//!   妨げない（ドロップ件数は公開する）。
//! - 消費者はポンプスレッドが所有する [`LiveAuditionSource`] であり、
//!   ブロック先頭でキューを吸い上げ、固定長ペンディング表へ入れてから
//!   フレーム単位で適用する。cpal コールバック自体はこのキューにも
//!   触らず、従来どおり SPSC リングから読むだけである。
//! - 試聴シンセのボイスは固定配列（割当なし）で、アタック／リリース
//!   ランプによりノート ON/OFF のクリックを抑える。
//! - イベント適用はサンプル（フレーム）単位で行い、ブロック分割に
//!   依存しない。遅延（`offset_frames`）もフレーム数で数える。
//!
//! SFZ の完全リアルタイム発音は T19 の範囲であり、本モジュールの
//! 試聴は簡易シンセによる即時発音のみを担う。SFZ 再生は従来の
//! オフライン経路（`kss-engine`）をそのまま使う。

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

use kss_core::SamplePos;

use crate::source::BlockSource;

/// 制御キューの容量（イベント数、2 の累乗）。
pub const CONTROL_CAPACITY: usize = 1024;
const MAX_VOICES: usize = 16;
const MAX_PENDING: usize = 32;
/// ノート ON 時のアタック（フレーム数。48kHz で約 2ms）。
const ATTACK_FRAMES: u32 = 96;
/// ノート OFF 時のリリース（フレーム数。48kHz で約 5ms）。
const RELEASE_FRAMES: u32 = 240;
/// ライブバス音量変更時のスムージング（フレーム数）。
const GAIN_RAMP_FRAMES: u32 = 256;
/// ドレイン時に一度へスタックへ読む最大件数。
const DRAIN_BATCH: usize = 64;

const KIND_NOTE_ON: u64 = 1;
const KIND_NOTE_OFF: u64 = 2;
const KIND_ALL_NOTES_OFF: u64 = 3;
const KIND_SET_GAIN: u64 = 4;

/// リアルタイム制御イベント（生産者がキューへ投入する単位）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ControlEvent {
    /// ノートオン。`offset_frames` は吸い上げ時点からの遅延フレーム数。
    NoteOn {
        /// MIDI ノート番号（0..=127）。
        note: u8,
        /// ベロシティ（1..=127）。
        velocity: u8,
        /// 適用までの遅延フレーム数。
        offset_frames: u32,
    },
    /// ノートオフ。
    NoteOff {
        /// MIDI ノート番号（0..=127）。
        note: u8,
        /// 適用までの遅延フレーム数。
        offset_frames: u32,
    },
    /// 発音中の全ノートをリリースする。
    AllNotesOff {
        /// 適用までの遅延フレーム数。
        offset_frames: u32,
    },
    /// ライブバスのゲイン（リニア）を変更する。
    SetMasterGain {
        /// 新しいゲイン（0.0 以上）。
        gain: f32,
        /// 適用までの遅延フレーム数。
        offset_frames: u32,
    },
}

impl ControlEvent {
    fn pack(self) -> u64 {
        match self {
            ControlEvent::NoteOn {
                note,
                velocity,
                offset_frames,
            } => {
                (KIND_NOTE_ON << 56)
                    | ((offset_frames.min(u16::MAX as u32) as u64) << 32)
                    | ((velocity as u64) << 8)
                    | note as u64
            }
            ControlEvent::NoteOff {
                note,
                offset_frames,
            } => {
                (KIND_NOTE_OFF << 56)
                    | ((offset_frames.min(u16::MAX as u32) as u64) << 32)
                    | note as u64
            }
            ControlEvent::AllNotesOff { offset_frames } => {
                (KIND_ALL_NOTES_OFF << 56) | ((offset_frames.min(u16::MAX as u32) as u64) << 32)
            }
            ControlEvent::SetMasterGain {
                gain,
                offset_frames,
            } => {
                (KIND_SET_GAIN << 56)
                    | ((offset_frames.min(u16::MAX as u32) as u64) << 40)
                    | (gain.to_bits() as u64 & 0xFFFF_FFFF)
            }
        }
    }

    fn unpack(packed: u64) -> Option<Self> {
        let kind = packed >> 56;
        let offset = ((packed >> 32) & 0xFFFF) as u32;
        // SetMasterGain は offset を bits 40..56 に置く（下位 40 bit はゲイン）。
        let gain_offset = ((packed >> 40) & 0xFFFF) as u32;
        let note = (packed & 0xFF) as u8;
        let velocity = ((packed >> 8) & 0xFF) as u8;
        match kind {
            KIND_NOTE_ON => Some(ControlEvent::NoteOn {
                note,
                velocity,
                offset_frames: offset,
            }),
            KIND_NOTE_OFF => Some(ControlEvent::NoteOff {
                note,
                offset_frames: offset,
            }),
            KIND_ALL_NOTES_OFF => Some(ControlEvent::AllNotesOff {
                offset_frames: offset,
            }),
            KIND_SET_GAIN => Some(ControlEvent::SetMasterGain {
                gain: f32::from_bits((packed & 0xFFFF_FFFF) as u32),
                offset_frames: gain_offset,
            }),
            _ => None,
        }
    }
}

/// 事前確保型マルチプロデューサ／単一コンシューマ制御キュー。
///
/// スロット予約は CAS ループ、書込みは原子的ストアのみ。
/// コンシューマがスロットを 0 へ戻してから tail を進めるため、
/// 予約済みだが未書込みのスロットを読んでも誤読しない
/// （0 を見たら次回ドレインへ持ち越す）。
pub struct ControlQueue {
    slots: Vec<AtomicU64>,
    mask: usize,
    head: AtomicUsize,
    tail: AtomicUsize,
    dropped: AtomicUsize,
}

impl std::fmt::Debug for ControlQueue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ControlQueue")
            .field("queued", &self.len())
            .field("dropped", &self.dropped())
            .finish()
    }
}

impl ControlQueue {
    /// 容量（イベント数）を 2 の累乗へ切り上げて確保する。
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(2).next_power_of_two();
        Self {
            slots: (0..cap).map(|_| AtomicU64::new(0)).collect(),
            mask: cap - 1,
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            dropped: AtomicUsize::new(0),
        }
    }

    /// 容量（イベント数）。
    pub fn capacity(&self) -> usize {
        self.slots.len()
    }

    /// キュー投入（生産者側）。満杯なら捨てて `false` を返す。
    pub fn push(&self, event: ControlEvent) -> bool {
        let packed = event.pack();
        loop {
            let head = self.head.load(Ordering::Relaxed);
            let tail = self.tail.load(Ordering::Acquire);
            if head.wrapping_sub(tail) >= self.capacity() {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                return false;
            }
            if self
                .head
                .compare_exchange_weak(
                    head,
                    head.wrapping_add(1),
                    Ordering::AcqRel,
                    Ordering::Relaxed,
                )
                .is_ok()
            {
                self.slots[head & self.mask].store(packed, Ordering::Release);
                return true;
            }
        }
    }

    /// 未読イベントを `out` へ最大件数だけ吸い上げる（消費者側、ポンプ専用）。
    ///
    /// 戻り値は吸い上げた件数。割当はしない。
    pub fn drain(&self, out: &mut [u64]) -> usize {
        let mut count = 0usize;
        while count < out.len() {
            let tail = self.tail.load(Ordering::Relaxed);
            let head = self.head.load(Ordering::Acquire);
            if tail >= head {
                break;
            }
            let value = self.slots[tail & self.mask].load(Ordering::Acquire);
            if value == 0 {
                // 他の生産者が予約済みだが書込み前。次回へ持ち越す。
                break;
            }
            self.slots[tail & self.mask].store(0, Ordering::Relaxed);
            self.tail.store(tail + 1, Ordering::Release);
            out[count] = value;
            count += 1;
        }
        count
    }

    /// 現在のキュー長（概算。生産者予約分を含むためドレイン可能数とは限らない）。
    pub fn len(&self) -> usize {
        let head = self.head.load(Ordering::Acquire);
        let tail = self.tail.load(Ordering::Acquire);
        head.wrapping_sub(tail)
    }

    /// 空か。
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 満杯で捨てたイベント数（累計）。
    pub fn dropped(&self) -> usize {
        self.dropped.load(Ordering::Relaxed)
    }

    /// 残っている全イベントを捨てる（コンシューマ側ドレインで消費する前提ではなく、
    /// 生産者停止後の片付け用。予約中スロットは次回書込みで上書きされる）。
    pub fn clear(&self) {
        for slot in &self.slots {
            slot.store(0, Ordering::Relaxed);
        }
        let head = self.head.load(Ordering::Acquire);
        self.tail.store(head, Ordering::Release);
    }
}

/// ライブ試聴の共有状態（発音中マスク・統計）。UI 側から読む。
#[derive(Debug)]
pub struct LiveState {
    active_words: [AtomicU64; 2],
    dropped_events: AtomicUsize,
    gain_bits: AtomicU32,
}

impl LiveState {
    fn new() -> Self {
        Self {
            active_words: [AtomicU64::new(0), AtomicU64::new(0)],
            dropped_events: AtomicUsize::new(0),
            gain_bits: AtomicU32::new(1.0f32.to_bits()),
        }
    }

    fn set_active(&self, note: u8, active: bool) {
        if note > 127 {
            return;
        }
        let word = &self.active_words[(note / 64) as usize];
        let bit = 1u64 << (note % 64);
        if active {
            word.fetch_or(bit, Ordering::Relaxed);
        } else {
            word.fetch_and(!bit, Ordering::Relaxed);
        }
    }

    fn clear_active(&self) {
        self.active_words[0].store(0, Ordering::Relaxed);
        self.active_words[1].store(0, Ordering::Relaxed);
    }
}

/// リアルタイム試聴ハンドル（生産者側）。複製して UI／MIDI へ渡す。
#[derive(Debug, Clone)]
pub struct LiveHandle {
    queue: Arc<ControlQueue>,
    state: Arc<LiveState>,
}

impl Default for LiveHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveHandle {
    /// 新しい制御キューと共有状態で作る。
    pub fn new() -> Self {
        Self {
            queue: Arc::new(ControlQueue::new(CONTROL_CAPACITY)),
            state: Arc::new(LiveState::new()),
        }
    }

    /// 制御キューへの参照（内部配線用）。
    pub fn queue(&self) -> &Arc<ControlQueue> {
        &self.queue
    }

    /// 任意の制御イベントを投入する。満杯なら捨てて `false`。
    pub fn push(&self, event: ControlEvent) -> bool {
        let ok = self.queue.push(event);
        if !ok {
            self.state.dropped_events.fetch_add(1, Ordering::Relaxed);
        }
        ok
    }

    /// ノートオン（遅延 0）。`velocity` が 0 の場合はノートオフとして扱う。
    pub fn note_on(&self, note: u8, velocity: u8, offset_frames: u32) -> bool {
        if note > 127 {
            return false;
        }
        if velocity == 0 {
            return self.note_off(note, offset_frames);
        }
        self.push(ControlEvent::NoteOn {
            note,
            velocity,
            offset_frames,
        })
    }

    /// ノートオフ（遅延 0）。
    pub fn note_off(&self, note: u8, offset_frames: u32) -> bool {
        if note > 127 {
            return false;
        }
        self.push(ControlEvent::NoteOff {
            note,
            offset_frames,
        })
    }

    /// 全ノートをリリースする。
    pub fn all_notes_off(&self, offset_frames: u32) -> bool {
        self.push(ControlEvent::AllNotesOff { offset_frames })
    }

    /// ライブバスのゲイン（リニア、0.0 以上）を変更する。
    pub fn set_master_gain(&self, gain: f32, offset_frames: u32) -> bool {
        let gain = if gain.is_finite() {
            gain.clamp(0.0, 4.0)
        } else {
            0.0
        };
        self.state
            .gain_bits
            .store(gain.to_bits(), Ordering::Relaxed);
        self.push(ControlEvent::SetMasterGain {
            gain,
            offset_frames,
        })
    }

    /// ライブバスのゲインを dB 指定で変更する（-60..=+24 dB に制限）。
    pub fn set_master_gain_db(&self, gain_db: f64) -> bool {
        let gain = kss_engine::db_to_linear(gain_db.clamp(-60.0, 24.0)).unwrap_or(1.0) as f32;
        self.set_master_gain(gain, 0)
    }

    /// 現在設定されているライブバスゲイン（リニア、UI 表示用）。
    pub fn master_gain(&self) -> f32 {
        f32::from_bits(self.state.gain_bits.load(Ordering::Relaxed))
    }

    /// 発音中と公開されているノート番号一覧（昇順）。
    pub fn active_notes(&self) -> Vec<u8> {
        let mut notes = Vec::new();
        for (wi, word) in self.state.active_words.iter().enumerate() {
            let mut bits = word.load(Ordering::Relaxed);
            while bits != 0 {
                let bit = bits.trailing_zeros() as usize;
                notes.push((wi * 64 + bit) as u8);
                bits &= bits - 1;
            }
        }
        notes
    }

    /// 発音中のノートがあるか。
    pub fn has_active_notes(&self) -> bool {
        self.state.active_words[0].load(Ordering::Relaxed) != 0
            || self.state.active_words[1].load(Ordering::Relaxed) != 0
    }

    /// キューに残っているイベント数（概算）。
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// 満杯で捨てたイベントの累計。
    pub fn dropped_events(&self) -> usize {
        self.state.dropped_events.load(Ordering::Relaxed) + self.queue.dropped()
    }

    /// 既存音源をラップして試聴可能な音源にする。
    pub fn wrap_source(&self, inner: Box<dyn BlockSource>) -> Box<dyn BlockSource> {
        Box::new(LiveAuditionSource::with_inner(
            Some(inner),
            Arc::clone(&self.queue),
            Arc::clone(&self.state),
        ))
    }

    /// 音源なしのライブ試聴専用音源（簡易シンセのみ）を作る。
    ///
    /// `sample_rate` が 0 の場合は既定（48kHz）を使う。
    pub fn audition_source(&self, sample_rate: u32, channels: u16) -> Box<dyn BlockSource> {
        Box::new(LiveAuditionSource::audition_only(
            Arc::clone(&self.queue),
            Arc::clone(&self.state),
            sample_rate,
            channels,
        ))
    }
}

/// パターン等のスケジュール済みイベント列をライブ試聴キューへ投入する。
///
/// 各エントリは `(offset_frames, note, velocity)` で、`velocity == 0` は
/// ノートオフとして投入する。投入できた件数を返す（満杯時は捨てる）。
pub fn schedule_pattern_events(handle: &LiveHandle, events: &[(u32, u8, u8)]) -> usize {
    let mut pushed = 0;
    for &(offset_frames, note, velocity) in events {
        let ok = if velocity == 0 {
            handle.note_off(note, offset_frames)
        } else {
            handle.note_on(note, velocity, offset_frames)
        };
        if ok {
            pushed += 1;
        }
    }
    pushed
}

#[derive(Debug, Clone, Copy)]
struct Voice {
    active: bool,
    note: u8,
    phase: f64,
    increment: f64,
    amplitude: f64,
    attack_pos: u32,
    releasing: bool,
    release_pos: u32,
    release_start: f64,
}

impl Voice {
    const INACTIVE: Self = Self {
        active: false,
        note: 0,
        phase: 0.0,
        increment: 0.0,
        amplitude: 0.0,
        attack_pos: 0,
        releasing: false,
        release_pos: 0,
        release_start: 0.0,
    };

    fn envelope(&self) -> f64 {
        if !self.active {
            return 0.0;
        }
        if self.releasing {
            if RELEASE_FRAMES == 0 {
                return 0.0;
            }
            let t = 1.0 - (self.release_pos as f64 / RELEASE_FRAMES as f64).min(1.0);
            return self.release_start * t;
        }
        (self.attack_pos as f64 / ATTACK_FRAMES as f64).min(1.0)
    }

    fn step(&mut self) -> f64 {
        if !self.active {
            return 0.0;
        }
        let value = self.phase.sin() * self.amplitude * self.envelope();
        self.phase += self.increment;
        if self.phase >= std::f64::consts::TAU {
            self.phase -= std::f64::consts::TAU;
        }
        if self.releasing {
            self.release_pos += 1;
            if self.release_pos >= RELEASE_FRAMES {
                self.active = false;
                self.releasing = false;
            }
        } else if self.attack_pos < ATTACK_FRAMES {
            self.attack_pos += 1;
        }
        value
    }
}

#[derive(Debug, Clone, Copy)]
struct PendingEvent {
    valid: bool,
    frames_until: u32,
    event: ControlEvent,
}

impl PendingEvent {
    const EMPTY: Self = Self {
        valid: false,
        frames_until: 0,
        event: ControlEvent::AllNotesOff { offset_frames: 0 },
    };
}

/// ポンプスレッドが所有するライブ試聴音源。
///
/// 内側の音源（タイムライン再生など）へライブ試聴シンセを重ね、
/// ライブバスゲインをフレーム単位でスムージングする。
/// 内側が無くても簡易シンセだけで鳴らせる（試聴専用）。
pub struct LiveAuditionSource {
    inner: Option<Box<dyn BlockSource>>,
    queue: Arc<ControlQueue>,
    state: Arc<LiveState>,
    default_sample_rate: u32,
    default_channels: u16,
    playing: bool,
    rendered_frames: i64,
    loop_range: Option<(SamplePos, SamplePos)>,
    voices: [Voice; MAX_VOICES],
    steal_counter: usize,
    pending: [PendingEvent; MAX_PENDING],
    gain_current: f32,
    gain_start: f32,
    gain_target: f32,
    gain_pos: u32,
    gain_total: u32,
}

impl std::fmt::Debug for LiveAuditionSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveAuditionSource")
            .field("playing", &self.playing)
            .field("has_inner", &self.inner.is_some())
            .field("queued", &self.queue.len())
            .finish_non_exhaustive()
    }
}

impl LiveAuditionSource {
    /// 内側音源をラップする。
    pub fn with_inner(
        inner: Option<Box<dyn BlockSource>>,
        queue: Arc<ControlQueue>,
        state: Arc<LiveState>,
    ) -> Self {
        let (sr, ch) = match &inner {
            Some(src) => (src.sample_rate(), src.channels()),
            None => (48_000, 2),
        };
        Self::new(inner, queue, state, sr, ch)
    }

    /// 試聴専用（内側音源なし）。`sample_rate` が 0 なら 48kHz。
    pub fn audition_only(
        queue: Arc<ControlQueue>,
        state: Arc<LiveState>,
        sample_rate: u32,
        channels: u16,
    ) -> Self {
        Self::new(
            None,
            queue,
            state,
            if sample_rate == 0 {
                48_000
            } else {
                sample_rate
            },
            if channels == 0 { 2 } else { channels },
        )
    }

    fn new(
        inner: Option<Box<dyn BlockSource>>,
        queue: Arc<ControlQueue>,
        state: Arc<LiveState>,
        sample_rate: u32,
        channels: u16,
    ) -> Self {
        Self {
            inner,
            queue,
            state,
            default_sample_rate: sample_rate,
            default_channels: channels,
            playing: false,
            rendered_frames: 0,
            loop_range: None,
            voices: [Voice::INACTIVE; MAX_VOICES],
            steal_counter: 0,
            pending: [PendingEvent::EMPTY; MAX_PENDING],
            gain_current: 1.0,
            gain_start: 1.0,
            gain_target: 1.0,
            gain_pos: 0,
            gain_total: 0,
        }
    }

    fn has_audible_work(&self) -> bool {
        self.playing
            || self.voices.iter().any(|v| v.active)
            || self.pending.iter().any(|p| p.valid)
            || !self.queue.is_empty()
    }

    fn insert_pending(&mut self, event: ControlEvent) {
        let offset = match event {
            ControlEvent::NoteOn { offset_frames, .. }
            | ControlEvent::NoteOff { offset_frames, .. }
            | ControlEvent::AllNotesOff { offset_frames }
            | ControlEvent::SetMasterGain { offset_frames, .. } => offset_frames,
        };
        for slot in &mut self.pending {
            if !slot.valid {
                *slot = PendingEvent {
                    valid: true,
                    frames_until: offset,
                    event: match event {
                        ControlEvent::NoteOn { note, velocity, .. } => ControlEvent::NoteOn {
                            note,
                            velocity,
                            offset_frames: 0,
                        },
                        ControlEvent::NoteOff { note, .. } => ControlEvent::NoteOff {
                            note,
                            offset_frames: 0,
                        },
                        ControlEvent::AllNotesOff { .. } => {
                            ControlEvent::AllNotesOff { offset_frames: 0 }
                        }
                        ControlEvent::SetMasterGain { gain, .. } => ControlEvent::SetMasterGain {
                            gain,
                            offset_frames: 0,
                        },
                    },
                };
                return;
            }
        }
        // ペンディング満杯: 公式に捨てる（リアルタイム側で詰まらせない）。
    }

    fn drain_queue(&mut self) {
        let mut batch = [0u64; DRAIN_BATCH];
        loop {
            let n = self.queue.drain(&mut batch);
            if n == 0 {
                break;
            }
            for packed in &batch[..n] {
                if let Some(event) = ControlEvent::unpack(*packed) {
                    self.insert_pending(event);
                }
            }
            if n < DRAIN_BATCH {
                break;
            }
        }
    }

    fn note_on(&mut self, note: u8, velocity: u8) {
        if note > 127 || velocity == 0 {
            return;
        }
        let freq = 440.0 * 2.0_f64.powf((note as f64 - 69.0) / 12.0);
        let sr = self.sample_rate().max(1) as f64;
        let increment = std::f64::consts::TAU * freq / sr;
        let amplitude = velocity as f64 / 127.0 * 0.25;
        // 同一ノートの再発音はリトリガー、それ以外は空き→リリース中→スティール。
        let mut target = None;
        for (i, voice) in self.voices.iter().enumerate() {
            if voice.active && voice.note == note {
                target = Some(i);
                break;
            }
        }
        if target.is_none() {
            for (i, voice) in self.voices.iter().enumerate() {
                if !voice.active {
                    target = Some(i);
                    break;
                }
            }
        }
        if target.is_none() {
            for (i, voice) in self.voices.iter().enumerate() {
                if voice.active && voice.releasing {
                    target = Some(i);
                    break;
                }
            }
        }
        let index = target.unwrap_or_else(|| {
            let i = self.steal_counter % MAX_VOICES;
            self.steal_counter += 1;
            i
        });
        self.voices[index] = Voice {
            active: true,
            note,
            phase: 0.0,
            increment,
            amplitude,
            attack_pos: 0,
            releasing: false,
            release_pos: 0,
            release_start: 0.0,
        };
        self.state.set_active(note, true);
    }

    fn note_off(&mut self, note: u8) {
        for voice in &mut self.voices {
            if voice.active && voice.note == note && !voice.releasing {
                voice.release_start = voice.envelope();
                voice.releasing = true;
                voice.release_pos = 0;
            }
        }
        self.state.set_active(note, false);
    }

    fn all_notes_off(&mut self) {
        for voice in &mut self.voices {
            if voice.active && !voice.releasing {
                voice.release_start = voice.envelope();
                voice.releasing = true;
                voice.release_pos = 0;
            }
        }
        self.state.clear_active();
    }

    fn silence_all(&mut self) {
        self.voices.fill(Voice::INACTIVE);
        self.state.clear_active();
    }

    fn apply_event(&mut self, event: ControlEvent) {
        match event {
            ControlEvent::NoteOn { note, velocity, .. } => self.note_on(note, velocity),
            ControlEvent::NoteOff { note, .. } => self.note_off(note),
            ControlEvent::AllNotesOff { .. } => self.all_notes_off(),
            ControlEvent::SetMasterGain { gain, .. } => {
                self.gain_start = self.gain_current;
                self.gain_target = if gain.is_finite() {
                    gain.clamp(0.0, 4.0)
                } else {
                    0.0
                };
                self.gain_pos = 0;
                self.gain_total = GAIN_RAMP_FRAMES;
            }
        }
    }

    fn gain_step(&mut self) -> f32 {
        if self.gain_pos < self.gain_total {
            self.gain_pos += 1;
            if self.gain_pos >= self.gain_total {
                self.gain_current = self.gain_target;
            } else {
                let t = self.gain_pos as f32 / self.gain_total as f32;
                self.gain_current = self.gain_start + (self.gain_target - self.gain_start) * t;
            }
        }
        self.gain_current
    }
}

impl BlockSource for LiveAuditionSource {
    fn process_block(&mut self, out: &mut [f32], frames: usize) -> Result<(), String> {
        let channels = self.channels().max(1) as usize;
        let needed = frames.saturating_mul(channels);
        if out.len() < needed {
            return Err(format!(
                "output buffer too small: need {needed}, got {}",
                out.len()
            ));
        }
        let target = &mut out[..needed];
        match &mut self.inner {
            Some(inner) => inner.process_block(&mut target[..needed], frames)?,
            None => target.fill(0.0),
        }
        self.drain_queue();
        for frame in 0..frames {
            // 期日のペンディングを小さな配列へ集めてから適用し（借用回避）、
            // その後残りへ1フレーム進める。
            let mut due = [ControlEvent::AllNotesOff { offset_frames: 0 }; MAX_PENDING];
            let mut due_count = 0usize;
            for slot in &mut self.pending {
                if slot.valid && slot.frames_until == 0 {
                    due[due_count] = slot.event;
                    due_count += 1;
                    slot.valid = false;
                }
            }
            for event in &due[..due_count] {
                self.apply_event(*event);
            }
            for slot in &mut self.pending {
                if slot.valid && slot.frames_until > 0 {
                    slot.frames_until -= 1;
                }
            }
            let gain = self.gain_step();
            let mut sum = 0.0f64;
            for voice in &mut self.voices {
                sum += voice.step();
            }
            if sum != 0.0 && gain != 0.0 {
                let sample = (sum * gain as f64) as f32;
                let base = frame * channels;
                for ch in 0..channels {
                    target[base + ch] += sample;
                }
            }
        }
        self.rendered_frames = self.rendered_frames.saturating_add(frames as i64);
        Ok(())
    }

    fn position(&self) -> SamplePos {
        match &self.inner {
            Some(inner) => inner.position(),
            None => SamplePos(self.rendered_frames),
        }
    }

    fn is_playing(&self) -> bool {
        match &self.inner {
            Some(inner) => inner.is_playing(),
            None => self.playing,
        }
    }

    fn needs_render(&self) -> bool {
        self.is_playing() || self.has_audible_work()
    }

    fn play(&mut self) {
        self.playing = true;
        if let Some(inner) = &mut self.inner {
            inner.play();
        }
    }

    fn stop(&mut self) {
        self.playing = false;
        if let Some(inner) = &mut self.inner {
            inner.stop();
        }
        // 試聴ノートはリリースして自然に消音させる（クリック回避）。
        self.all_notes_off();
    }

    fn seek(&mut self, position: SamplePos) {
        if let Some(inner) = &mut self.inner {
            inner.seek(position);
        }
        self.rendered_frames = position.get();
        self.pending.fill(PendingEvent::EMPTY);
        self.silence_all();
    }

    fn set_loop(&mut self, range: Option<(SamplePos, SamplePos)>) -> Result<(), String> {
        match &mut self.inner {
            Some(inner) => inner.set_loop(range),
            None => {
                if let Some((start, end)) = range
                    && end <= start
                {
                    return Err(format!(
                        "loop end {} must be greater than start {}",
                        end.get(),
                        start.get()
                    ));
                }
                self.loop_range = range;
                Ok(())
            }
        }
    }

    fn loop_range(&self) -> Option<(SamplePos, SamplePos)> {
        match &self.inner {
            Some(inner) => inner.loop_range(),
            None => self.loop_range,
        }
    }

    fn sample_rate(&self) -> u32 {
        match &self.inner {
            Some(inner) => inner.sample_rate(),
            None => self.default_sample_rate,
        }
    }

    fn channels(&self) -> u16 {
        match &self.inner {
            Some(inner) => inner.channels(),
            None => self.default_channels,
        }
    }

    fn total_samples(&self) -> i64 {
        match &self.inner {
            Some(inner) => inner.total_samples(),
            None => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render_blocks(
        source: &mut LiveAuditionSource,
        total_frames: usize,
        blocks: &[usize],
    ) -> Vec<f32> {
        let channels = source.channels() as usize;
        let mut out = vec![0.0f32; total_frames * channels];
        let mut offset = 0usize;
        for &block in blocks {
            let slice = &mut out[offset * channels..(offset + block) * channels];
            source.process_block(slice, block).unwrap();
            offset += block;
        }
        assert_eq!(offset, total_frames);
        out
    }

    fn audition() -> (LiveHandle, LiveAuditionSource) {
        let handle = LiveHandle::new();
        let source = LiveAuditionSource::audition_only(
            Arc::clone(handle.queue()),
            Arc::clone(&handle.state),
            48_000,
            2,
        );
        (handle, source)
    }

    #[test]
    fn note_on_off_roundtrip_produces_sound_headless() {
        let (handle, mut source) = audition();
        source.play();
        assert!(handle.note_on(69, 100, 0));
        let on = render_blocks(&mut source, 4_800, &[4_800]);
        assert!(on.iter().any(|s| *s != 0.0), "note on must sound");
        assert!(handle.active_notes().contains(&69));
        assert!(handle.note_off(69, 0));
        let off = render_blocks(&mut source, 4_800, &[4_800]);
        // リリースランプ後は無音へ収束する。
        assert!(off[off.len() - 4..].iter().all(|s| *s == 0.0));
        assert!(!handle.active_notes().contains(&69));
    }

    #[test]
    fn live_rendering_is_block_split_independent() {
        let run = |blocks: &[usize]| -> Vec<f32> {
            let (handle, mut source) = audition();
            source.play();
            assert!(handle.note_on(60, 100, 100));
            handle.note_on(64, 80, 200);
            handle.set_master_gain(0.5, 50);
            handle.note_off(60, 2_000);
            handle.all_notes_off(5_000);
            render_blocks(&mut source, 9_600, blocks)
        };
        let whole = run(&[9_600]);
        let ones: Vec<usize> = vec![1; 9_600];
        let split = run(&ones);
        assert_eq!(whole, split);
        assert!(whole.iter().any(|s| *s != 0.0));
    }

    #[test]
    fn velocity_zero_is_note_off_and_invalid_note_is_rejected() {
        let (handle, mut source) = audition();
        source.play();
        assert!(handle.note_on(60, 100, 0));
        let _ = render_blocks(&mut source, 480, &[480]);
        assert!(handle.active_notes().contains(&60));
        assert!(handle.note_on(60, 0, 0));
        let _ = render_blocks(&mut source, 480, &[480]);
        assert!(!handle.active_notes().contains(&60));
        assert!(!handle.note_on(200, 100, 0));
        assert!(!handle.note_off(200, 0));
    }

    #[test]
    fn queue_push_pop_roundtrip() {
        let queue = ControlQueue::new(4);
        assert_eq!(queue.capacity(), 4);
        assert!(queue.push(ControlEvent::NoteOn {
            note: 60,
            velocity: 100,
            offset_frames: 5,
        }));
        let mut batch = [0u64; 4];
        let n = queue.drain(&mut batch);
        assert_eq!(n, 1);
        assert_eq!(
            ControlEvent::unpack(batch[0]),
            Some(ControlEvent::NoteOn {
                note: 60,
                velocity: 100,
                offset_frames: 5,
            })
        );
        assert_eq!(queue.drain(&mut batch), 0);
    }

    #[test]
    fn schedule_pattern_events_reaches_live_voices() {
        let (handle, mut source) = audition();
        source.play();
        // Retro パターン等のスケジュール投入 (offset, note, velocity) をそのまま流し込む。
        let pushed = schedule_pattern_events(
            &handle,
            &[(0, 60, 100), (480, 64, 90), (960, 60, 0), (960, 64, 0)],
        );
        assert_eq!(pushed, 4);
        let out = render_blocks(&mut source, 4_800, &[4_800]);
        assert!(
            out.iter().any(|s| *s != 0.0),
            "scheduled pattern must sound"
        );
    }

    #[test]
    fn master_gain_db_changes_live_level() {
        let (handle, mut source) = audition();
        source.play();
        handle.note_on(69, 127, 0);
        // ゲイン 1 と -12dB でピークが変わること。
        let loud = render_blocks(&mut source, 2_400, &[2_400]);
        let loud_peak = loud.iter().fold(0.0f32, |a, s| a.max(s.abs()));
        handle.all_notes_off(0);
        let _ = render_blocks(&mut source, 1_200, &[1_200]);
        handle.set_master_gain_db(-12.0);
        handle.note_on(69, 127, 0);
        let quiet = render_blocks(&mut source, 2_400, &[2_400]);
        // ゲインランプ（256f）とアタック完了後の後半で測る。
        let quiet_peak = quiet[2_400..].iter().fold(0.0f32, |a, s| a.max(s.abs()));
        assert!(loud_peak > 0.0);
        assert!(
            quiet_peak < loud_peak * 0.6,
            "quiet {quiet_peak} should be well below loud {loud_peak}"
        );
    }
}
