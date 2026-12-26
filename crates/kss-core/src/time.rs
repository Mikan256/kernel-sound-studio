//! 時間モデル: サンプル位置を正とし、テンポマップ経由で拍（tick）・秒・小節へ双方向変換する。
//!
//! 音楽位置は「クォーターノート（1 拍）あたり [`PPQ`] ティック」の整数ティックで保持する。
//! テンポはマイクロ BPM（BPM × 1_000_000 の整数）で持ち、変換はすべて有理数演算で行い、
//! サンプル／ティックへの丸めは「最も近い整数へ、真ん中の場合は偶数へ（ties-to-even）」で
//! 決定論的に 1 回だけ行う。これによりセグメントを跨いでも丸め誤差が蓄積しない。

use std::cmp::Ordering;

use crate::error::{CoreError, Result};

/// 1 拍（クォーターノート）あたりのティック数。
pub const PPQ: i64 = 960;
/// BPM をマイクロ BPM にするための倍率。
const MICRO: i128 = 1_000_000;

/// サンプルレート（正の整数のみ）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SampleRate(u32);

impl SampleRate {
    /// 正のレートのみ受け付ける。
    pub fn new(hz: u32) -> Result<Self> {
        if hz == 0 {
            return Err(CoreError::InvalidInput(
                "sample rate must be positive".into(),
            ));
        }
        Ok(Self(hz))
    }

    /// Hz を返す。
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// サンプル位置（モデルの正）。負値は 0 の前方を表す。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct SamplePos(pub i64);

impl SamplePos {
    /// 0 サンプル。
    pub const ZERO: Self = Self(0);
    /// 内部値を返す。
    pub const fn get(self) -> i64 {
        self.0
    }
}

/// テンポマップ上の拍位置（[`PPQ`] 分解能の整数ティック）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct TickPos(pub i64);

impl TickPos {
    /// 0 ティック（曲頭）。
    pub const ZERO: Self = Self(0);
    /// 内部値を返す。
    pub const fn get(self) -> i64 {
        self.0
    }
}

/// テンポ（マイクロ BPM、正のみ）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MicroBpm(i64);

impl MicroBpm {
    /// マイクロ BPM を直接与える（BPM × 1_000_000）。正のみ。
    pub fn new(micro: i64) -> Result<Self> {
        if micro <= 0 {
            return Err(CoreError::InvalidTempo(format!(
                "bpm must be positive, got micro-bpm {micro}"
            )));
        }
        Ok(Self(micro))
    }

    /// BPM（f64）からマイクロ BPM を作る。有限かつ正の BPM を最も近いマイクロ BPM へ
    /// ties-to-even で丸め、0 になる場合は不正として拒否する。
    pub fn from_bpm_f64(bpm: f64) -> Result<Self> {
        if !bpm.is_finite() || bpm <= 0.0 {
            return Err(CoreError::InvalidTempo(format!(
                "bpm must be finite and positive, got {bpm}"
            )));
        }
        let scaled = bpm * 1_000_000.0;
        if scaled > i64::MAX as f64 {
            return Err(CoreError::InvalidTempo(format!("bpm too large: {bpm}")));
        }
        let micro = scaled.round_ties_even() as i64;
        Self::new(micro)
    }

    /// マイクロ BPM 値を返す。
    pub const fn micro(self) -> i64 {
        self.0
    }

    /// BPM として f64 で返す（表示・UI 用。内部計算には使わない）。
    pub fn as_bpm_f64(self) -> f64 {
        self.0 as f64 / 1_000_000.0
    }
}

/// テンポイベント（ティック位置と、その位置から有効なテンポ）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TempoEvent {
    /// イベントのティック位置。
    pub tick: TickPos,
    /// その位置から有効なテンポ。
    pub bpm: MicroBpm,
}

// ---- 有理数（内部用） ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rational {
    num: i128, // 分子
    den: i128, // 分母（常に正、約分済み）
}

fn gcd(a: i128, b: i128) -> i128 {
    let (mut x, mut y) = (a.unsigned_abs(), b.unsigned_abs());
    while y != 0 {
        let t = x % y;
        x = y;
        y = t;
    }
    // x == 0 の場合は b を返す (den > 0 前提なので 0 にはならない)
    x as i128
}

impl Rational {
    fn new(num: i128, den: i128) -> Self {
        assert!(den != 0);
        let (num, den) = if den < 0 { (-num, -den) } else { (num, den) };
        if num == 0 {
            return Rational { num: 0, den: 1 };
        }
        let g = gcd(num, den);
        Rational {
            num: num / g,
            den: den / g,
        }
    }

    fn from_int(v: i128) -> Self {
        Rational { num: v, den: 1 }
    }

    fn add(self, other: Rational) -> Rational {
        Rational::new(
            self.num
                .saturating_mul(other.den)
                .saturating_add(other.num.saturating_mul(self.den)),
            self.den.saturating_mul(other.den),
        )
    }

    fn sub(self, other: Rational) -> Rational {
        self.add(Rational {
            num: -other.num,
            den: other.den,
        })
    }

    /// （整数 a / b）倍する。
    fn mul_ratio(self, a: i128, b: i128) -> Rational {
        Rational::new(self.num.saturating_mul(a), self.den.saturating_mul(b))
    }

    fn cmp_rational(self, other: Rational) -> Ordering {
        let l = self.num.saturating_mul(other.den);
        let r = other.num.saturating_mul(self.den);
        l.cmp(&r)
    }

    /// 最も近い整数へ ties-to-even で丸める。
    fn round_ties_even(self) -> i64 {
        let q = self.num.div_euclid(self.den);
        let r = self.num.rem_euclid(self.den); // 0 <= r < den
        let twice = r.saturating_mul(2);
        let rounded = match twice.cmp(&self.den) {
            Ordering::Less => q,
            Ordering::Greater => q + 1,
            // 真ん中: 偶数側へ。
            Ordering::Equal => {
                if q % 2 == 0 {
                    q
                } else {
                    q + 1
                }
            }
        };
        rounded.clamp(i64::MIN as i128, i64::MAX as i128) as i64
    }

    fn to_f64(self) -> f64 {
        self.num as f64 / self.den as f64
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Segment {
    tick: i64,
    bpm: MicroBpm,
    start_sample: Rational, // このティックに対応する正確なサンプル位置
}

/// テンポマップ。ティック 0 がサンプル 0 にアンカーされ、最初のイベントはティック 0。
/// イベントはティック順に保持され、同一ティックへの再登録は置換する。
#[derive(Debug, Clone, PartialEq)]
pub struct TempoMap {
    sample_rate: SampleRate,
    segments: Vec<Segment>,
}

impl TempoMap {
    /// 単一テンポ（120 BPM 等）のマップを曲頭から作る。
    pub fn new(sample_rate: SampleRate, initial_bpm: MicroBpm) -> Self {
        TempoMap {
            sample_rate,
            segments: vec![Segment {
                tick: 0,
                bpm: initial_bpm,
                start_sample: Rational::from_int(0),
            }],
        }
    }

    /// イベント列から構築する。空は不正。ティック 0 のイベントが無い場合は自動で挿入せず、
    /// 先頭イベントのテンポをティック 0 に遡って適用する（アンカーはティック 0 = サンプル 0）。
    /// ティックが負のイベントは不正として拒否し、同一ティックの重複は
    /// 入力順で後勝ちに正規化する（ティック 0 の競合も後勝ち）。
    pub fn from_events(sample_rate: SampleRate, mut events: Vec<TempoEvent>) -> Result<Self> {
        if events.is_empty() {
            return Err(CoreError::InvalidTempo(
                "tempo map needs at least one event".into(),
            ));
        }
        if events.iter().any(|e| e.tick.get() < 0) {
            return Err(CoreError::InvalidTempo(
                "tempo event tick must be >= 0".into(),
            ));
        }
        // 安定ソートで入力順を保ち、同一ティックは後勝ちに畳み込む。
        events.sort_by_key(|e| e.tick.get());
        let mut deduped: Vec<TempoEvent> = Vec::with_capacity(events.len());
        for e in events {
            if let Some(last) = deduped.last_mut() {
                let last: &mut TempoEvent = last;
                if last.tick == e.tick {
                    last.bpm = e.bpm;
                    continue;
                }
            }
            deduped.push(e);
        }
        // ティック 0 にアンカーするため、先頭が 0 より後なら 0 へ遡って同じテンポで始める。
        if deduped[0].tick.get() != 0 {
            let first = deduped[0];
            deduped.insert(
                0,
                TempoEvent {
                    tick: TickPos::ZERO,
                    bpm: first.bpm,
                },
            );
        }
        Ok(Self::build(sample_rate, &deduped))
    }

    fn build(sample_rate: SampleRate, events: &[TempoEvent]) -> Self {
        let mut segments: Vec<Segment> = Vec::with_capacity(events.len());
        let mut start = Rational::from_int(0);
        for (i, e) in events.iter().enumerate() {
            if i > 0 {
                let prev = &segments[i - 1];
                let delta_ticks = (e.tick.get() - prev.tick) as i128;
                // samples = ticks * sr * 60 * 1e6 / (micro_bpm * PPQ)
                let delta = Rational::new(delta_ticks, 1).mul_ratio(
                    sample_rate.get() as i128 * 60 * MICRO,
                    prev.bpm.micro() as i128 * PPQ as i128,
                );
                start = prev.start_sample.add(delta);
            }
            segments.push(Segment {
                tick: e.tick.get(),
                bpm: e.bpm,
                start_sample: start,
            });
        }
        TempoMap {
            sample_rate,
            segments,
        }
    }

    /// このマップのサンプルレート。
    pub fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }

    /// イベント一覧（ティック順）。
    pub fn events(&self) -> Vec<TempoEvent> {
        self.segments
            .iter()
            .map(|s| TempoEvent {
                tick: TickPos(s.tick),
                bpm: s.bpm,
            })
            .collect()
    }

    /// テンポイベントを追加・置換してマップを再構築する。ティックは 0 以上。
    pub fn upsert_event(&mut self, tick: TickPos, bpm: MicroBpm) -> Result<()> {
        if tick.get() < 0 {
            return Err(CoreError::InvalidTempo(format!(
                "tempo event tick must be >= 0, got {}",
                tick.get()
            )));
        }
        let mut events = self.events();
        if let Some(existing) = events.iter_mut().find(|e| e.tick == tick) {
            existing.bpm = bpm;
        } else {
            events.push(TempoEvent { tick, bpm });
        }
        *self = Self::from_events(self.sample_rate, events)?;
        Ok(())
    }

    /// テンポイベントを削除する。ティック 0 のイベント（アンカー）と存在しないティックは不正。
    pub fn remove_event(&mut self, tick: TickPos) -> Result<()> {
        if tick.get() == 0 {
            return Err(CoreError::InvalidTempo(
                "cannot remove the tempo event at tick 0".into(),
            ));
        }
        let mut events = self.events();
        let before = events.len();
        events.retain(|e| e.tick != tick);
        if events.len() == before {
            return Err(CoreError::InvalidTempo(format!(
                "no tempo event at tick {}",
                tick.get()
            )));
        }
        *self = Self::from_events(self.sample_rate, events)?;
        Ok(())
    }

    fn segment_for_tick(&self, tick: i64) -> &Segment {
        // tick < 0 も含め、先行する最後のセグメント（無ければ先頭）を外挿に使う。
        let mut current = &self.segments[0];
        for seg in &self.segments {
            if seg.tick <= tick {
                current = seg;
            } else {
                break;
            }
        }
        current
    }

    fn segment_for_sample(&self, sample: Rational) -> &Segment {
        let mut current = &self.segments[0];
        for seg in &self.segments {
            if sample.cmp_rational(seg.start_sample) != Ordering::Less {
                current = seg;
            } else {
                break;
            }
        }
        current
    }

    fn samples_per_tick_ratio(&self, bpm: MicroBpm) -> (i128, i128) {
        (
            self.sample_rate.get() as i128 * 60 * MICRO,
            bpm.micro() as i128 * PPQ as i128,
        )
    }

    /// ティック → サンプル（ties-to-even で 1 回だけ丸める）。
    pub fn ticks_to_samples(&self, tick: TickPos) -> SamplePos {
        let seg = self.segment_for_tick(tick.get());
        let (num, den) = self.samples_per_tick_ratio(seg.bpm);
        let delta = Rational::new((tick.get() - seg.tick) as i128, 1).mul_ratio(num, den);
        SamplePos(seg.start_sample.add(delta).round_ties_even())
    }

    /// サンプル → ティック（ties-to-even で 1 回だけ丸める）。
    pub fn samples_to_ticks(&self, sample: SamplePos) -> TickPos {
        let sample_r = Rational::from_int(sample.get() as i128);
        let seg = self.segment_for_sample(sample_r);
        let (num, den) = self.samples_per_tick_ratio(seg.bpm);
        // ticks = seg.tick + (sample - seg.start) * den / num
        let delta = sample_r.sub(seg.start_sample).mul_ratio(den, num);
        let exact = delta.add(Rational::from_int(seg.tick as i128));
        TickPos(exact.round_ties_even())
    }

    /// ティックに対応するテンポ。
    pub fn bpm_at_tick(&self, tick: TickPos) -> MicroBpm {
        self.segment_for_tick(tick.get()).bpm
    }

    /// サンプル位置に対応するテンポ。
    pub fn bpm_at_sample(&self, sample: SamplePos) -> MicroBpm {
        self.segment_for_sample(Rational::from_int(sample.get() as i128))
            .bpm
    }

    /// サンプル → 秒（表示・入出力用）。
    pub fn samples_to_seconds(&self, sample: SamplePos) -> f64 {
        sample.get() as f64 / self.sample_rate.get() as f64
    }

    /// 秒 → サンプル（有限・正負を許し、ties-to-even で丸める）。
    pub fn seconds_to_samples(&self, seconds: f64) -> Result<SamplePos> {
        if !seconds.is_finite() {
            return Err(CoreError::InvalidInput(format!(
                "seconds must be finite, got {seconds}"
            )));
        }
        let exact = seconds * self.sample_rate.get() as f64;
        if exact > i64::MAX as f64 || exact < i64::MIN as f64 {
            return Err(CoreError::InvalidInput(format!(
                "seconds out of sample range: {seconds}"
            )));
        }
        Ok(SamplePos(exact.round_ties_even() as i64))
    }

    /// ティック → 秒（正確なサンプル位置から求める）。
    pub fn ticks_to_seconds(&self, tick: TickPos) -> f64 {
        let seg = self.segment_for_tick(tick.get());
        let (num, den) = self.samples_per_tick_ratio(seg.bpm);
        let delta = Rational::new((tick.get() - seg.tick) as i128, 1).mul_ratio(num, den);
        seg.start_sample.add(delta).to_f64() / self.sample_rate.get() as f64
    }

    /// 秒 → ティック。
    pub fn seconds_to_ticks(&self, seconds: f64) -> Result<TickPos> {
        Ok(self.samples_to_ticks(self.seconds_to_samples(seconds)?))
    }
}

/// 拍子。`beat_unit` は音符の種類（4 = クォーターノート）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeSignature {
    beats_per_bar: u32,
    beat_unit: u32,
}

impl TimeSignature {
    /// 4/4 が既定。
    pub const DEFAULT: Self = TimeSignature {
        beats_per_bar: 4,
        beat_unit: 4,
    };

    /// `beats_per_bar` 拍子、`beat_unit` 分音符の拍子を作る。
    /// `beat_unit` は 2 の累乗（1〜128）で、`beats_per_bar` は正。
    pub fn new(beats_per_bar: u32, beat_unit: u32) -> Result<Self> {
        if beats_per_bar == 0 {
            return Err(CoreError::InvalidTimeSignature(
                "beats_per_bar must be positive".into(),
            ));
        }
        if !matches!(beat_unit, 1 | 2 | 4 | 8 | 16 | 32 | 64 | 128) {
            return Err(CoreError::InvalidTimeSignature(format!(
                "beat_unit must be a power of two in 1..=128, got {beat_unit}"
            )));
        }
        Ok(TimeSignature {
            beats_per_bar,
            beat_unit,
        })
    }

    /// 1 小節の拍数。
    pub const fn beats_per_bar(self) -> u32 {
        self.beats_per_bar
    }

    /// 拍を表す音符（分母）。
    pub const fn beat_unit(self) -> u32 {
        self.beat_unit
    }

    /// 1 拍あたりのティック数。
    pub fn ticks_per_beat(self) -> i64 {
        PPQ * 4 / self.beat_unit as i64
    }

    /// 1 小節あたりのティック数。
    pub fn ticks_per_bar(self) -> i64 {
        self.ticks_per_beat() * self.beats_per_bar as i64
    }
}

impl Default for TimeSignature {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// 小節・拍への分解。`bar_index` は 0 ベース、`beat_in_bar` は 0 ベース。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BarPosition {
    /// 小節番号（0 ベース）。
    pub bar_index: i64,
    /// 小節内の拍（0 ベース）。
    pub beat_in_bar: u32,
    /// 拍内のティック（0 〜 ticks_per_beat-1）。
    pub tick_in_beat: i64,
}

impl TempoMap {
    /// ティックを拍子に従って小節・拍・拍内ティックへ分解する。
    pub fn tick_to_barbeat(&self, tick: TickPos, sig: TimeSignature) -> BarPosition {
        let per_bar = sig.ticks_per_bar();
        let per_beat = sig.ticks_per_beat();
        let bar_index = tick.get().div_euclid(per_bar);
        let in_bar = tick.get().rem_euclid(per_bar);
        BarPosition {
            bar_index,
            beat_in_bar: (in_bar / per_beat) as u32,
            tick_in_beat: in_bar % per_beat,
        }
    }

    /// 小節・拍・拍内ティックからティックへ戻す。範囲外の拍・ティックは不正。
    pub fn barbeat_to_tick(&self, pos: BarPosition, sig: TimeSignature) -> Result<TickPos> {
        if pos.beat_in_bar >= sig.beats_per_bar {
            return Err(CoreError::InvalidTimeSignature(format!(
                "beat_in_bar {} out of range for {} beats per bar",
                pos.beat_in_bar, sig.beats_per_bar
            )));
        }
        if pos.tick_in_beat < 0 || pos.tick_in_beat >= sig.ticks_per_beat() {
            return Err(CoreError::InvalidTimeSignature(format!(
                "tick_in_beat {} out of range 0..{}",
                pos.tick_in_beat,
                sig.ticks_per_beat()
            )));
        }
        let tick = pos
            .bar_index
            .checked_mul(sig.ticks_per_bar())
            .and_then(|b| b.checked_add(pos.beat_in_bar as i64 * sig.ticks_per_beat()))
            .and_then(|b| b.checked_add(pos.tick_in_beat))
            .ok_or_else(|| CoreError::InvalidTimeSignature("bar position overflow".into()))?;
        Ok(TickPos(tick))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sr(hz: u32) -> SampleRate {
        SampleRate::new(hz).unwrap()
    }

    fn bpm(v: f64) -> MicroBpm {
        MicroBpm::from_bpm_f64(v).unwrap()
    }

    /// 決定的疑似乱数（テスト専用）。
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
    }

    #[test]
    fn constant_tempo_conversions() {
        // 48kHz / 120BPM: 1 拍 = 0.5 秒 = 24000 サンプル、1 ティック = 25 サンプル。
        let map = TempoMap::new(sr(48_000), bpm(120.0));
        assert_eq!(map.ticks_to_samples(TickPos(960)), SamplePos(24_000));
        assert_eq!(map.ticks_to_samples(TickPos(1)), SamplePos(25));
        assert_eq!(map.ticks_to_samples(TickPos(480)), SamplePos(12_000));
        assert_eq!(map.samples_to_ticks(SamplePos(24_000)), TickPos(960));
        assert_eq!(map.samples_to_ticks(SamplePos(12_025)), TickPos(481));
        assert_eq!(map.ticks_to_samples(TickPos::ZERO), SamplePos::ZERO);
        assert!((map.ticks_to_seconds(TickPos(960)) - 0.5).abs() < 1e-12);
        assert_eq!(map.seconds_to_samples(0.5).unwrap(), SamplePos(24_000));
        assert_eq!(map.seconds_to_ticks(0.5).unwrap(), TickPos(960));
        assert_eq!(map.samples_to_seconds(SamplePos(48_000)), 1.0);
    }

    #[test]
    fn tempo_change_boundary() {
        // 120BPM で 4 拍、以降 60BPM。48kHz。
        let map = TempoMap::from_events(
            sr(48_000),
            vec![
                TempoEvent {
                    tick: TickPos(0),
                    bpm: bpm(120.0),
                },
                TempoEvent {
                    tick: TickPos(3840),
                    bpm: bpm(60.0),
                },
            ],
        )
        .unwrap();
        // 境界は 4 * 24000 = 96000。
        assert_eq!(map.ticks_to_samples(TickPos(3840)), SamplePos(96_000));
        // その後 1 拍 = 48000 サンプル。
        assert_eq!(map.ticks_to_samples(TickPos(4800)), SamplePos(144_000));
        assert_eq!(map.samples_to_ticks(SamplePos(144_000)), TickPos(4800));
        assert_eq!(map.samples_to_ticks(SamplePos(96_000)), TickPos(3840));
        assert_eq!(map.bpm_at_tick(TickPos(3839)), bpm(120.0));
        assert_eq!(map.bpm_at_tick(TickPos(3840)), bpm(60.0));
        assert_eq!(map.bpm_at_sample(SamplePos(95_999)), bpm(120.0));
        assert_eq!(map.bpm_at_sample(SamplePos(96_000)), bpm(60.0));
        // 5 拍目終わり = 96k + 2 拍 * 48k = 192k = 4 秒。
        assert!((map.ticks_to_seconds(TickPos(5760)) - 4.0).abs() < 1e-12);
        assert_eq!(map.seconds_to_ticks(4.0).unwrap(), TickPos(5760));
    }

    #[test]
    fn rounding_is_ties_to_even_and_deterministic() {
        // 48kHz / 6000BPM: 1 ティック = 0.5 サンプル。
        let map = TempoMap::new(sr(48_000), bpm(6000.0));
        assert_eq!(map.ticks_to_samples(TickPos(1)), SamplePos(0)); // 0.5 -> 偶数 0
        assert_eq!(map.ticks_to_samples(TickPos(3)), SamplePos(2)); // 1.5 -> 偶数 2
        assert_eq!(map.ticks_to_samples(TickPos(5)), SamplePos(2)); // 2.5 -> 偶数 2
        assert_eq!(map.ticks_to_samples(TickPos(7)), SamplePos(4)); // 3.5 -> 偶数 4
        // 逆方向: 120BPM / 48k では 1 ティック = 25 サンプルなので半ティック = 12.5 サンプル。
        let map120 = TempoMap::new(sr(48_000), bpm(120.0));
        assert_eq!(map120.samples_to_ticks(SamplePos(12)), TickPos(0)); // 0.48 -> 0
        assert_eq!(map120.samples_to_ticks(SamplePos(13)), TickPos(1)); // 0.52 -> 1
        // 秒 -> サンプルも ties-to-even: sr=2Hz なら 0.75 秒 = 1.5 サンプル -> 2、1.25 秒 = 2.5 -> 2。
        let tiny = TempoMap::new(sr(2), bpm(120.0));
        assert_eq!(tiny.seconds_to_samples(0.75).unwrap(), SamplePos(2));
        assert_eq!(tiny.seconds_to_samples(1.25).unwrap(), SamplePos(2));
        assert_eq!(tiny.seconds_to_samples(1.75).unwrap(), SamplePos(4));
        // 負側も ties-to-even: -0.5 -> 0、-1.5 -> -2。
        assert_eq!(tiny.seconds_to_samples(-0.25).unwrap(), SamplePos(0));
        assert_eq!(tiny.seconds_to_samples(-0.75).unwrap(), SamplePos(-2));
    }

    #[test]
    fn invalid_inputs_rejected() {
        assert!(SampleRate::new(0).is_err());
        assert!(MicroBpm::from_bpm_f64(0.0).is_err());
        assert!(MicroBpm::from_bpm_f64(-10.0).is_err());
        assert!(MicroBpm::from_bpm_f64(f64::NAN).is_err());
        assert!(MicroBpm::from_bpm_f64(f64::INFINITY).is_err());
        assert!(MicroBpm::new(0).is_err());
        let mut map = TempoMap::new(sr(48_000), bpm(120.0));
        assert!(map.upsert_event(TickPos(-1), bpm(60.0)).is_err());
        assert!(map.remove_event(TickPos(0)).is_err());
        assert!(map.remove_event(TickPos(999)).is_err());
        assert!(map.seconds_to_samples(f64::NAN).is_err());
        assert!(TempoMap::from_events(sr(48_000), vec![]).is_err());
        assert!(TimeSignature::new(0, 4).is_err());
        assert!(TimeSignature::new(4, 3).is_err());
        assert!(TimeSignature::new(4, 0).is_err());
    }

    #[test]
    fn upsert_and_remove_events() {
        let mut map = TempoMap::new(sr(48_000), bpm(120.0));
        map.upsert_event(TickPos(1920), bpm(60.0)).unwrap();
        assert_eq!(map.ticks_to_samples(TickPos(2880)), SamplePos(96_000));
        // 同一ティックの置換。
        map.upsert_event(TickPos(1920), bpm(240.0)).unwrap();
        assert_eq!(map.events().len(), 2);
        assert_eq!(map.bpm_at_tick(TickPos(1920)), bpm(240.0));
        map.remove_event(TickPos(1920)).unwrap();
        assert_eq!(map.events().len(), 1);
        assert_eq!(map.ticks_to_samples(TickPos(2880)), SamplePos(72_000));
    }

    #[test]
    fn first_event_after_zero_is_anchored_at_zero() {
        // ティック 0 のイベントが無ければ、先頭テンポで曲頭から始まる。
        let map = TempoMap::from_events(
            sr(48_000),
            vec![TempoEvent {
                tick: TickPos(1920),
                bpm: bpm(60.0),
            }],
        )
        .unwrap();
        assert_eq!(map.events()[0].tick, TickPos(0));
        assert_eq!(map.ticks_to_samples(TickPos(960)), SamplePos(48_000));
    }

    #[test]
    fn duplicate_ticks_last_wins() {
        let map = TempoMap::from_events(
            sr(48_000),
            vec![
                TempoEvent {
                    tick: TickPos(0),
                    bpm: bpm(100.0),
                },
                TempoEvent {
                    tick: TickPos(0),
                    bpm: bpm(120.0),
                },
            ],
        )
        .unwrap();
        assert_eq!(map.events().len(), 1);
        assert_eq!(map.bpm_at_tick(TickPos(0)), bpm(120.0));
    }

    #[test]
    fn barbeat_conversion() {
        let map = TempoMap::new(sr(48_000), bpm(120.0));
        let sig44 = TimeSignature::DEFAULT;
        assert_eq!(sig44.ticks_per_beat(), 960);
        assert_eq!(sig44.ticks_per_bar(), 3840);
        assert_eq!(
            map.tick_to_barbeat(TickPos(0), sig44),
            BarPosition {
                bar_index: 0,
                beat_in_bar: 0,
                tick_in_beat: 0
            }
        );
        assert_eq!(
            map.tick_to_barbeat(TickPos(1000), sig44),
            BarPosition {
                bar_index: 0,
                beat_in_bar: 1,
                tick_in_beat: 40
            }
        );
        assert_eq!(
            map.tick_to_barbeat(TickPos(3840), sig44),
            BarPosition {
                bar_index: 1,
                beat_in_bar: 0,
                tick_in_beat: 0
            }
        );
        // 負ティックも床除算で整合する。
        assert_eq!(
            map.tick_to_barbeat(TickPos(-1), sig44),
            BarPosition {
                bar_index: -1,
                beat_in_bar: 3,
                tick_in_beat: 959
            }
        );
        // 6/8: 1 拍 = 480 ティック、1 小節 = 2880。
        let sig68 = TimeSignature::new(6, 8).unwrap();
        assert_eq!(sig68.ticks_per_beat(), 480);
        assert_eq!(
            map.tick_to_barbeat(TickPos(2880), sig68),
            BarPosition {
                bar_index: 1,
                beat_in_bar: 0,
                tick_in_beat: 0
            }
        );
        for tick in [-10_000, -1, 0, 1, 959, 960, 3841, 123_456] {
            let pos = map.tick_to_barbeat(TickPos(tick), sig44);
            assert_eq!(map.barbeat_to_tick(pos, sig44).unwrap(), TickPos(tick));
        }
        // 範囲外はエラー。
        assert!(
            map.barbeat_to_tick(
                BarPosition {
                    bar_index: 0,
                    beat_in_bar: 4,
                    tick_in_beat: 0
                },
                sig44
            )
            .is_err()
        );
        assert!(
            map.barbeat_to_tick(
                BarPosition {
                    bar_index: 0,
                    beat_in_bar: 0,
                    tick_in_beat: 960
                },
                sig44
            )
            .is_err()
        );
        assert!(
            map.barbeat_to_tick(
                BarPosition {
                    bar_index: 0,
                    beat_in_bar: 0,
                    tick_in_beat: -1
                },
                sig44
            )
            .is_err()
        );
    }

    /// 性質: 往復誤差と単調性。
    #[test]
    fn property_roundtrip_and_monotonic() {
        let map = TempoMap::from_events(
            sr(44_100),
            vec![
                TempoEvent {
                    tick: TickPos(0),
                    bpm: bpm(90.0),
                },
                TempoEvent {
                    tick: TickPos(960 * 4),
                    bpm: bpm(140.0),
                },
                TempoEvent {
                    tick: TickPos(960 * 9),
                    bpm: bpm(60.0),
                },
            ],
        )
        .unwrap();
        let mut rng = Lcg(0x1234_5678_9abc_def0);
        // tick -> sample -> tick 誤差は最大 1 ティック以内。
        for _ in 0..20_000 {
            let tick = rng.range(-4_800, 96_000);
            let sample = map.ticks_to_samples(TickPos(tick));
            let back = map.samples_to_ticks(sample);
            assert!(
                (back.get() - tick).abs() <= 1,
                "tick {tick} -> sample {} -> tick {} (err > 1)",
                sample.get(),
                back.get()
            );
            // sample -> tick -> sample 誤差は最大サンプル/ティック分以内。
            let cand = map.ticks_to_samples(back);
            // このマップの samples/tick は最大でも 60BPM@44.1k で 735、1 ティック許容 + 丸め 1。
            assert!(
                (cand.get() - sample.get()).abs() <= 736,
                "sample {} -> tick {} -> {}",
                sample.get(),
                back.get(),
                cand.get()
            );
        }
        // 全順序走査での単調性。
        let mut prev = i64::MIN;
        for tick in -4_800..=96_000 {
            let s = map.ticks_to_samples(TickPos(tick)).get();
            assert!(s >= prev, "non-monotonic at tick {tick}: {s} < {prev}");
            prev = s;
        }
        let mut prev = i64::MIN;
        let mut sample = -10_000i64;
        while sample <= 200_000 {
            let t = map.samples_to_ticks(SamplePos(sample)).get();
            assert!(t >= prev, "non-monotonic at sample {sample}");
            prev = t;
            sample += 37;
        }
    }

    #[test]
    fn property_seconds_roundtrip() {
        let map = TempoMap::new(sr(48_000), bpm(123.45));
        let mut rng = Lcg(42);
        for _ in 0..5_000 {
            let sample = rng.range(0, 10_000_000);
            let seconds = map.samples_to_seconds(SamplePos(sample));
            assert_eq!(map.seconds_to_samples(seconds).unwrap(), SamplePos(sample));
        }
    }
}
