//! 外部 `sfizz_render` を使う決定的オフライン SFZ レンダリング。
//!
//! `libsfizz` / `sfizz.clap` を Rust ワークスペースへ直結せず（ADR-0007 / ADR-0008）、
//! BSD-2-Clause の `sfizz_render` 実行ファイルを別プロセスとして呼び出します。
//! MIDI イベント列は一時 SMF（Standard MIDI File）へ書き出し、sfizz_render が
//! 出力した WAV を [`AudioBuffer`] としてエンジンへ取り込みます。
//!
//! - 実行ファイル探索: 環境変数 `KSS_SFIZZ_RENDER` → `PATH` 上の `sfizz_render`
//! - SFZ 未指定・ファイル不在・実行ファイル不在・実行失敗はそれぞれ明示エラー
//! - 一時ファイルはレンダ終了時に必ず削除する

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::audio::AudioBuffer;
use crate::error::{EngineError, Result};
use crate::midi::{MidiEvent, MidiEventKind};
use crate::wav::decode_wav;

/// 外部 SFZ レンダラ実行ファイルを指定する環境変数。
pub const SFIZZ_RENDER_ENV: &str = "KSS_SFIZZ_RENDER";

const MIDI_PPQ: u16 = 960;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// SFZ パスを検証して絶対パスへ正規化する。
///
/// 空パスは [`EngineError::SfzNotSpecified`]、存在しない／ファイルでないパスは
/// [`EngineError::SfzNotFound`] を返す。
pub fn validate_sfz_path(path: &Path) -> Result<PathBuf> {
    if path.as_os_str().is_empty() {
        return Err(EngineError::SfzNotSpecified);
    }
    if !path.is_file() {
        return Err(EngineError::SfzNotFound(path.to_path_buf()));
    }
    std::fs::canonicalize(path).or_else(|_| Ok(path.to_path_buf()))
}

/// 外部 `sfizz_render` 実行ファイルを解決する。
///
/// `KSS_SFIZZ_RENDER` が設定されていればそのパスを使い（ファイルでなければ
/// 明示エラー）、無ければ `PATH` から `sfizz_render`（Windows は `.exe` も）を探す。
pub fn resolve_sfizz_render() -> Result<PathBuf> {
    if let Some(raw) = std::env::var_os(SFIZZ_RENDER_ENV) {
        let path = PathBuf::from(raw);
        if path.as_os_str().is_empty() {
            return Err(EngineError::SfzRendererUnavailable(format!(
                "{SFIZZ_RENDER_ENV} is set but empty"
            )));
        }
        if !path.is_file() {
            return Err(EngineError::SfzRendererUnavailable(format!(
                "{SFIZZ_RENDER_ENV} points to {}, which is not a file",
                path.display()
            )));
        }
        return Ok(path);
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        let names: &[&str] = if cfg!(windows) {
            &["sfizz_render.exe", "sfizz_render"]
        } else {
            &["sfizz_render"]
        };
        for dir in std::env::split_paths(&path_var) {
            for name in names {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
    }
    Err(EngineError::SfzRendererUnavailable(format!(
        "sfizz_render was not found in PATH; install sfizz or set {SFIZZ_RENDER_ENV}=/path/to/sfizz_render"
    )))
}

/// SFZ ファイルと外部 `sfizz_render` 実行ファイルの組。
#[derive(Debug, Clone)]
pub struct SfzRenderer {
    sfz_path: PathBuf,
    executable: PathBuf,
}

impl SfzRenderer {
    /// SFZ を検証し、利用可能な `sfizz_render` を解決して作る。
    pub fn new(sfz_path: impl AsRef<Path>) -> Result<Self> {
        let sfz_path = validate_sfz_path(sfz_path.as_ref())?;
        let executable = resolve_sfizz_render()?;
        Ok(Self {
            sfz_path,
            executable,
        })
    }

    /// 実行ファイルを明示して作る（テスト・独自配置用）。
    pub fn new_with_executable(
        sfz_path: impl AsRef<Path>,
        executable: impl Into<PathBuf>,
    ) -> Result<Self> {
        let sfz_path = validate_sfz_path(sfz_path.as_ref())?;
        let executable = executable.into();
        if !executable.is_file() {
            return Err(EngineError::SfzRendererUnavailable(format!(
                "sfizz_render executable not found at {}",
                executable.display()
            )));
        }
        Ok(Self {
            sfz_path,
            executable,
        })
    }

    /// 対象 SFZ（絶対パス）。
    pub fn sfz_path(&self) -> &Path {
        &self.sfz_path
    }

    /// 使用する `sfizz_render` 実行ファイル。
    pub fn executable(&self) -> &Path {
        &self.executable
    }

    /// MIDI イベント列を SFZ でレンダし、指定フレーム数・チャンネル数の音声を返す。
    ///
    /// イベント位置は `sample_rate` に基づくサンプル位置から SMF のティックへ変換する。
    /// sfizz_render の出力が要求より短い区間は無音で埋め、長い区間は切り詰める。
    pub fn render_events(
        &self,
        sample_rate: u32,
        channels: u16,
        events: &[MidiEvent],
        frames: u64,
    ) -> Result<AudioBuffer> {
        if sample_rate == 0 {
            return Err(EngineError::InvalidInput(
                "sample rate must be positive".into(),
            ));
        }
        if channels != 1 && channels != 2 {
            return Err(EngineError::InvalidInput(format!(
                "channels {channels} not supported; only mono/stereo are supported"
            )));
        }
        let frames_usize = usize::try_from(frames)
            .map_err(|_| EngineError::InvalidInput("frame count overflows usize".into()))?;
        if events.is_empty() || frames == 0 {
            return AudioBuffer::new(sample_rate, channels, frames_usize);
        }

        let temp = TempWorkspace::create()?;
        let midi_path = temp.dir.join("events.mid");
        let wav_path = temp.dir.join("render.wav");
        let tempo_us = midi_tempo_us(sample_rate);
        let midi_bytes = build_smf(sample_rate, tempo_us, events);
        std::fs::write(&midi_path, &midi_bytes).map_err(|source| EngineError::Io {
            path: midi_path.clone(),
            source,
        })?;

        let sfz_dir = self
            .sfz_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let output = Command::new(&self.executable)
            .current_dir(&sfz_dir)
            .arg("--sfz")
            .arg(&self.sfz_path)
            .arg("--midi")
            .arg(&midi_path)
            .arg("--wav")
            .arg(&wav_path)
            .arg("--samplerate")
            .arg(sample_rate.to_string())
            .arg("--blocksize")
            .arg("1024")
            .arg("--polyphony")
            .arg("64")
            .arg("--use-eot")
            .output()
            .map_err(|e| {
                EngineError::SfzRendererUnavailable(format!(
                    "failed to launch {}: {e}",
                    self.executable.display()
                ))
            })?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let detail = stderr.trim();
            return Err(EngineError::SfzRenderFailed(format!(
                "sfizz_render exited with {}: {}",
                output.status,
                if detail.is_empty() {
                    "(no stderr)"
                } else {
                    detail
                }
            )));
        }
        if !wav_path.is_file() {
            return Err(EngineError::SfzRenderFailed(format!(
                "sfizz_render did not write {}",
                wav_path.display()
            )));
        }
        let bytes = std::fs::read(&wav_path).map_err(|source| EngineError::Io {
            path: wav_path.clone(),
            source,
        })?;
        let rendered = decode_wav(&bytes).map_err(|e| {
            EngineError::SfzRenderFailed(format!("failed to decode sfizz_render output: {e}"))
        })?;
        if rendered.sample_rate() != sample_rate {
            return Err(EngineError::SfzRenderFailed(format!(
                "sfizz_render output sample rate {} does not match requested {sample_rate}",
                rendered.sample_rate()
            )));
        }
        remix_to(&rendered, sample_rate, channels, frames_usize)
    }
}

fn remix_to(
    source: &AudioBuffer,
    sample_rate: u32,
    channels: u16,
    frames: usize,
) -> Result<AudioBuffer> {
    let mut out = AudioBuffer::new(sample_rate, channels, frames)?;
    let src_channels = source.channels() as usize;
    let dst_channels = channels as usize;
    let copy_frames = frames.min(source.frames());
    let src = source.samples();
    let dst = out.samples_mut();
    for frame in 0..copy_frames {
        let src_base = frame * src_channels;
        let dst_base = frame * dst_channels;
        match (src_channels, dst_channels) {
            (1, 1) => {
                dst[dst_base] = src[src_base];
            }
            (1, 2) => {
                let s = src[src_base];
                dst[dst_base] = s;
                dst[dst_base + 1] = s;
            }
            (2, 1) => {
                dst[dst_base] = (src[src_base] + src[src_base + 1]) * 0.5;
            }
            (2, 2) => {
                dst[dst_base] = src[src_base];
                dst[dst_base + 1] = src[src_base + 1];
            }
            _ => {
                for ch in 0..dst_channels {
                    let src_ch = if src_channels == 1 { 0 } else { ch };
                    dst[dst_base + ch] = src[src_base + src_ch];
                }
            }
        }
    }
    Ok(out)
}

struct TempWorkspace {
    dir: PathBuf,
}

impl TempWorkspace {
    fn create() -> Result<Self> {
        let base = std::env::temp_dir();
        for _ in 0..32 {
            let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let dir = base.join(format!(
                "kss-sfz-{}-{}-{counter}-{nanos}",
                std::process::id(),
                std::thread::current().name().unwrap_or("main")
            ));
            match std::fs::create_dir(&dir) {
                Ok(()) => return Ok(Self { dir }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(source) => {
                    return Err(EngineError::Io { path: dir, source });
                }
            }
        }
        Err(EngineError::SfzRenderFailed(
            "could not allocate a temporary directory for sfizz_render".into(),
        ))
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// 1 ティックがサンプル位置とほぼ一致するようにテンポ（us/quarter）を選ぶ。
///
/// 48 kHz では 960 PPQ・20,000 us/quarter となり、1 ティック = 1 サンプルになる。
fn midi_tempo_us(sample_rate: u32) -> u32 {
    let raw = (1_000_000u64 * MIDI_PPQ as u64 + sample_rate as u64 / 2) / sample_rate as u64;
    raw.clamp(1, 0xFF_FFFF) as u32
}

fn sample_to_tick(sample: i64, sample_rate: u32, tempo_us: u32) -> u32 {
    if sample <= 0 {
        return 0;
    }
    let numerator = sample as i128 * MIDI_PPQ as i128 * 1_000_000i128;
    let denominator = sample_rate as i128 * tempo_us as i128;
    let tick = (numerator + denominator / 2) / denominator;
    tick.clamp(0, u32::MAX as i128) as u32
}

fn push_vlq(buf: &mut Vec<u8>, mut value: u32) {
    let mut tmp = [0u8; 5];
    let mut n = 0usize;
    loop {
        tmp[n] = (value & 0x7F) as u8;
        n += 1;
        value >>= 7;
        if value == 0 {
            break;
        }
    }
    for i in (0..n).rev() {
        let mut b = tmp[i];
        if i > 0 {
            b |= 0x80;
        }
        buf.push(b);
    }
}

/// エンジンの MIDI イベント列から SMF 形式 0（1 トラック）を構築する。
pub fn build_smf(sample_rate: u32, tempo_us: u32, events: &[MidiEvent]) -> Vec<u8> {
    struct Timed<'a> {
        tick: u32,
        order: u8,
        event: &'a MidiEvent,
    }
    let mut timed: Vec<Timed<'_>> = events
        .iter()
        .map(|e| {
            let order = match e.kind {
                MidiEventKind::NoteOff { .. } => 0u8,
                MidiEventKind::NoteOn { .. } => 1u8,
            };
            Timed {
                tick: sample_to_tick(e.sample.get(), sample_rate, tempo_us),
                order,
                event: e,
            }
        })
        .collect();
    timed.sort_by_key(|t| {
        let note = match t.event.kind {
            MidiEventKind::NoteOff { note } | MidiEventKind::NoteOn { note, .. } => note,
        };
        (t.tick, t.order, note)
    });

    let mut track = Vec::new();
    // テンポメタイベント（tick 0）。
    push_vlq(&mut track, 0);
    track.extend_from_slice(&[0xFF, 0x51, 0x03]);
    let tempo = tempo_us.min(0xFF_FFFF);
    track.extend_from_slice(&[(tempo >> 16) as u8, (tempo >> 8) as u8, tempo as u8]);

    let mut prev_tick = 0u32;
    for t in timed {
        let delta = t.tick.saturating_sub(prev_tick);
        push_vlq(&mut track, delta);
        match t.event.kind {
            MidiEventKind::NoteOn { note, velocity } => {
                track.extend_from_slice(&[0x90, note & 0x7F, velocity & 0x7F]);
            }
            MidiEventKind::NoteOff { note } => {
                track.extend_from_slice(&[0x80, note & 0x7F, 0]);
            }
        }
        prev_tick = t.tick;
    }
    // End of Track（直前のイベントと同じティック）。
    push_vlq(&mut track, 0);
    track.extend_from_slice(&[0xFF, 0x2F, 0x00]);

    let mut out = Vec::with_capacity(14 + 8 + track.len());
    out.extend_from_slice(b"MThd");
    out.extend_from_slice(&6u32.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes()); // format 0
    out.extend_from_slice(&1u16.to_be_bytes()); // one track
    out.extend_from_slice(&MIDI_PPQ.to_be_bytes());
    out.extend_from_slice(b"MTrk");
    out.extend_from_slice(&(track.len() as u32).to_be_bytes());
    out.extend_from_slice(&track);
    out
}

/// SFZ と MIDI イベント列から直接オフライン音声を生成するヘルパ。
pub fn render_sfz_offline(
    sfz_path: impl AsRef<Path>,
    sample_rate: u32,
    channels: u16,
    events: &[MidiEvent],
    frames: u64,
) -> Result<AudioBuffer> {
    let renderer = SfzRenderer::new(sfz_path)?;
    renderer.render_events(sample_rate, channels, events, frames)
}
