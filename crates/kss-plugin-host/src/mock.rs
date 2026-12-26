//! ビルトインの決定的参照プラグイン（CI 用の OSS モック）。
//!
//! 外部配布物（sfizz.clap 等）が無い環境でも、プラグインのライフサイクル・
//! 状態保存／復元・レイテンシ・MIDI イベント・クラッシュ隔離を検証できる
//! ようにした純 Rust の参照実装。状態は固定長バイナリで、同じ入力に対して
//! 常に同じ出力を返す。
//!
//! 実 CLAP プラグインは同じワーカー境界の向こう側（別プロセス）で動かす。
//! sfizz.clap は nightly 配布物でありリポジトリに同梱していないため、
//! ワーカーアダプタを差し替える設計にしている。

use std::collections::BTreeMap;
use std::f64::consts::TAU;

use crate::error::{PluginError, Result};
use crate::types::{PluginDescriptor, PluginEvent, PluginEventKind, PluginFormat};

/// 参照プラグインの状態マジック。
pub const MOCK_STATE_MAGIC: &[u8; 8] = b"KSSMOCK1";
/// 状態フォーマット版。
pub const MOCK_STATE_VERSION: u32 = 1;

/// ビルトイン参照プラグインのディスクリプタ一覧。
pub fn builtin_descriptors() -> Vec<PluginDescriptor> {
    vec![
        PluginDescriptor::new("mock.clap.gain", "Mock CLAP Gain", PluginFormat::Clap, 0),
        PluginDescriptor::new(
            "mock.clap.delay64",
            "Mock CLAP Delay 64",
            PluginFormat::Clap,
            64,
        ),
        PluginDescriptor::new(
            "mock.clap.delay16",
            "Mock CLAP Delay 16",
            PluginFormat::Clap,
            16,
        ),
        PluginDescriptor::new("mock.vst3.gain", "Mock VST3 Gain", PluginFormat::Vst3, 0),
    ]
}

/// ディスクリプタ ID からビルトインを引く。
pub fn builtin_descriptor(id: &str) -> Option<PluginDescriptor> {
    builtin_descriptors().into_iter().find(|d| d.id == id)
}

/// `delayNN` / `lat_NN` 形式の ID からレイテンシを読み取る。
fn latency_from_id(id: &str) -> Option<u32> {
    for marker in ["delay", "lat_"] {
        if let Some(idx) = id.find(marker) {
            let digits: String = id[idx + marker.len()..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if !digits.is_empty() {
                return digits.parse::<u32>().ok();
            }
        }
    }
    None
}

#[derive(Debug, Clone, Copy)]
struct Voice {
    phase: f64,
    increment: f64,
    amplitude: f64,
}

/// 決定的な参照プラグイン。ゲイン（dB）・サンプル遅延・簡易 MIDI 発音を持つ。
#[derive(Debug, Clone)]
pub struct MockPlugin {
    id: String,
    gain_db: f32,
    latency_samples: u32,
    delay_channels: usize,
    delay: Vec<f32>,
    delay_pos: usize,
    voices: BTreeMap<u8, Voice>,
    sample_rate: u32,
}

impl MockPlugin {
    /// ディスクリプタと任意の保存状態からインスタンスを作る。
    pub fn new(descriptor: &PluginDescriptor, initial_state: Option<&[u8]>) -> Result<Self> {
        let latency_samples = latency_from_id(&descriptor.id).unwrap_or(descriptor.latency_samples);
        let mut plugin = Self {
            id: descriptor.id.clone(),
            gain_db: 0.0,
            latency_samples,
            delay_channels: 1,
            delay: Vec::new(),
            delay_pos: 0,
            voices: BTreeMap::new(),
            sample_rate: 48_000,
        };
        plugin.rebuild_delay();
        if let Some(state) = initial_state {
            plugin.load_state(state)?;
        }
        Ok(plugin)
    }

    /// プラグイン ID。
    pub fn id(&self) -> &str {
        &self.id
    }

    /// 報告レイテンシ（サンプル）。
    pub fn latency_samples(&self) -> u32 {
        self.latency_samples
    }

    /// 現在のゲイン（dB）。
    pub fn gain_db(&self) -> f32 {
        self.gain_db
    }

    /// 状態を固定長バイナリへ保存する。
    pub fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(20);
        out.extend_from_slice(MOCK_STATE_MAGIC);
        out.extend_from_slice(&MOCK_STATE_VERSION.to_le_bytes());
        out.extend_from_slice(&self.gain_db.to_bits().to_le_bytes());
        out.extend_from_slice(&self.latency_samples.to_le_bytes());
        out
    }

    /// 固定長バイナリから状態を復元する。壊れた状態は拒否して変更しない。
    pub fn load_state(&mut self, bytes: &[u8]) -> Result<()> {
        if bytes.len() != 20 {
            return Err(PluginError::State(format!(
                "mock state must be 20 bytes, got {}",
                bytes.len()
            )));
        }
        if &bytes[0..8] != MOCK_STATE_MAGIC {
            return Err(PluginError::State("mock state magic mismatch".into()));
        }
        let version = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        if version != MOCK_STATE_VERSION {
            return Err(PluginError::State(format!(
                "unsupported mock state version {version}"
            )));
        }
        let gain_bits = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
        let gain_db = f32::from_bits(gain_bits);
        if !gain_db.is_finite() {
            return Err(PluginError::State("mock state gain is not finite".into()));
        }
        let latency = u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        if latency > 1_000_000 {
            return Err(PluginError::State(format!(
                "mock state latency {latency} is too large"
            )));
        }
        // 検証をすべて済ませてから反映する（不正状態で部分変更しない）。
        self.gain_db = gain_db;
        self.latency_samples = latency;
        self.rebuild_delay();
        Ok(())
    }

    fn rebuild_delay(&mut self) {
        let frames = self.latency_samples as usize;
        let channels = self.delay_channels.max(1);
        self.delay = vec![0.0; frames.saturating_mul(channels)];
        self.delay_pos = 0;
    }

    /// パラメータ設定（`gain_db` / `latency_samples`）。
    pub fn set_parameter(&mut self, key: &str, value: f64) -> Result<()> {
        if !value.is_finite() {
            return Err(PluginError::InvalidInput(format!(
                "parameter {key} must be finite"
            )));
        }
        match key {
            "gain_db" => {
                self.gain_db = value as f32;
                Ok(())
            }
            "latency_samples" => {
                if value < 0.0 || value > 1_000_000.0 || value.fract() != 0.0 {
                    return Err(PluginError::InvalidInput(format!(
                        "latency_samples must be an integer in 0..=1000000, got {value}"
                    )));
                }
                self.latency_samples = value as u32;
                self.rebuild_delay();
                Ok(())
            }
            _ => Err(PluginError::InvalidInput(format!(
                "unknown mock parameter {key}"
            ))),
        }
    }

    /// 音声をインプレース処理する。状態（遅延ライン・発音）は呼び出し間で保持され、
    /// ブロック分割に依存しない。
    pub fn process(
        &mut self,
        samples: &mut [f32],
        channels: u16,
        sample_rate: u32,
        events: &[PluginEvent],
    ) -> Result<()> {
        if channels == 0 || sample_rate == 0 {
            return Err(PluginError::InvalidInput(
                "channels and sample_rate must be positive".into(),
            ));
        }
        let ch = channels as usize;
        if !samples.len().is_multiple_of(ch) {
            return Err(PluginError::InvalidInput(format!(
                "sample count {} is not divisible by channels {channels}",
                samples.len()
            )));
        }
        if self.sample_rate != sample_rate {
            self.sample_rate = sample_rate;
            self.voices.clear();
        }
        if self.delay_channels != ch {
            self.delay_channels = ch;
            self.rebuild_delay();
        }
        let frames = samples.len() / ch;
        let linear_gain = 10.0_f64.powf(self.gain_db as f64 / 20.0);

        // フレームごとにイベントを適用し、ゲイン→シンセ→遅延の順で処理する。
        let mut event_cursor = 0usize;
        for frame in 0..frames {
            while event_cursor < events.len() && events[event_cursor].frame as usize <= frame {
                self.apply_event(events[event_cursor].kind);
                event_cursor += 1;
            }
            let synth = if self.voices.is_empty() {
                0.0_f32
            } else {
                let mut sum = 0.0_f64;
                for voice in self.voices.values_mut() {
                    sum += voice.phase.sin() * voice.amplitude;
                    voice.phase += voice.increment;
                    if voice.phase >= TAU {
                        voice.phase -= TAU;
                    }
                }
                sum as f32
            };
            let base = frame * ch;
            for c in 0..ch {
                let mixed = samples[base + c] as f64 * linear_gain + synth as f64;
                if self.latency_samples == 0 {
                    samples[base + c] = mixed as f32;
                } else {
                    let idx = self.delay_pos * ch + c;
                    let delayed = self.delay.get(idx).copied().unwrap_or(0.0);
                    if idx < self.delay.len() {
                        self.delay[idx] = mixed as f32;
                    }
                    samples[base + c] = delayed;
                }
            }
            if self.latency_samples > 0 {
                self.delay_pos += 1;
                if self.delay_pos >= self.delay.len() {
                    self.delay_pos = 0;
                }
            }
        }
        Ok(())
    }

    fn apply_event(&mut self, kind: PluginEventKind) {
        match kind {
            PluginEventKind::NoteOn { note, velocity } => {
                if note > 127 || velocity == 0 || self.sample_rate == 0 {
                    return;
                }
                let freq = 440.0 * 2.0_f64.powf((note as f64 - 69.0) / 12.0);
                self.voices.insert(
                    note,
                    Voice {
                        phase: 0.0,
                        increment: TAU * freq / self.sample_rate as f64,
                        amplitude: velocity as f64 / 127.0 * 0.2,
                    },
                );
            }
            PluginEventKind::NoteOff { note } => {
                self.voices.remove(&note);
            }
        }
    }
}
