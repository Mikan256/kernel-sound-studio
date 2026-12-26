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

// ---- CLAP ワーカー経路（T19、ADR-0009） ----

/// `sfizz.clap` を指す環境変数。
pub const SFIZZ_CLAP_ENV: &str = "KSS_SFIZZ_CLAP";
/// C++ CLAP ワーカー実行ファイルを指す環境変数。
pub const CLAP_WORKER_ENV: &str = "KSS_CLAP_WORKER";

fn exe_sibling_candidates(names: &[&str]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for name in names {
            out.push(dir.join(name));
            out.push(dir.join("plugins").join(name));
        }
    }
    out
}

fn env_file(env: &str) -> Result<Option<PathBuf>> {
    match std::env::var_os(env) {
        None => Ok(None),
        Some(raw) => {
            let path = PathBuf::from(raw);
            if path.as_os_str().is_empty() || !path.is_file() {
                return Err(EngineError::SfzRendererUnavailable(format!(
                    "{env} points to {}, which is not a file",
                    path.display()
                )));
            }
            Ok(Some(path))
        }
    }
}

/// `sfizz.clap` 実行ファイルを解決する。
///
/// 探索順: `KSS_SFIZZ_CLAP` → 実行ファイル隣/`plugins/` → カレントの
/// `sfizz.clap` / `plugins/sfizz.clap`。環境変数が設定済みで不正な場合は
/// 明示エラー（フォールバックせず設定ミスを表面化する）。
pub fn resolve_sfizz_clap() -> Result<PathBuf> {
    if let Some(p) = env_file(SFIZZ_CLAP_ENV)? {
        return Ok(p);
    }
    let mut candidates = exe_sibling_candidates(&["sfizz.clap"]);
    candidates.push(PathBuf::from("sfizz.clap"));
    candidates.push(PathBuf::from("plugins").join("sfizz.clap"));
    for c in candidates {
        if c.is_file() {
            return Ok(c);
        }
    }
    Err(EngineError::SfzRendererUnavailable(format!(
        "sfizz.clap was not found; set {SFIZZ_CLAP_ENV}=/path/to/sfizz.clap \
         or place sfizz.clap next to the executable (or in plugins/)"
    )))
}

/// C++ CLAP ワーカー (`kss-clap-worker`) を解決する。
///
/// 探索順: `KSS_CLAP_WORKER` → 実行ファイル隣の `kss-clap-worker` →
/// カレントの `kss-clap-worker` / `native/clap-worker/kss-clap-worker`。
pub fn resolve_clap_worker() -> Result<PathBuf> {
    if let Some(p) = env_file(CLAP_WORKER_ENV)? {
        return Ok(p);
    }
    let mut candidates = exe_sibling_candidates(&["kss-clap-worker"]);
    candidates.push(PathBuf::from("kss-clap-worker"));
    candidates.push(PathBuf::from("native/clap-worker/kss-clap-worker"));
    for c in candidates {
        if c.is_file() {
            return Ok(c);
        }
    }
    Err(EngineError::SfzRendererUnavailable(format!(
        "kss-clap-worker was not found; build native/clap-worker/build.sh \
         or set {CLAP_WORKER_ENV}=/path/to/kss-clap-worker"
    )))
}

/// レンダに使われた SFZ バックエンド。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SfzBackend {
    /// 外部 C++ CLAP ワーカーで `sfizz.clap` を別プロセス実行。
    Clap {
        /// プラグイン報告レイテンシ（サンプル）。
        latency_samples: u32,
    },
    /// 従来の外部 `sfizz_render` オフライン合成。
    SfizzRender,
}

impl SfzBackend {
    /// 表示用ラベル。
    pub fn label(&self) -> String {
        match self {
            SfzBackend::Clap { latency_samples } => {
                format!("sfizz.clap (CLAP worker, latency {latency_samples} samples)")
            }
            SfzBackend::SfizzRender => "sfizz_render".to_string(),
        }
    }
}

/// CLAP レンダの付随情報（レイテンシ・保存状態）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClapRenderInfo {
    /// プラグイン報告レイテンシ（サンプル、PDC 用）。
    pub latency_samples: u32,
    /// ワーカーが保存したプラグイン状態バイト列（復元に再利用できる）。
    pub state: Option<Vec<u8>>,
}

/// 統一 SFZ レンダ結果（バックエンド情報付き）。
#[derive(Debug, Clone)]
pub struct SfzRenderOutcome {
    /// レンダ済み音声。
    pub buffer: AudioBuffer,
    /// 使用したバックエンド。
    pub backend: SfzBackend,
    /// CLAP 経路で保存された状態（sfizz_render 経路では `None`）。
    pub state: Option<Vec<u8>>,
}

/// 外部 C++ CLAP ワーカーで `sfizz.clap` を別プロセス合成するレンダラ。
///
/// ワーカーはレンダごとに子プロセス起動されるため、プラグインの
/// abort/segfault はこのエラーとして返り、ホストは巻き込まれない。
#[derive(Debug, Clone)]
pub struct SfzClapRenderer {
    sfz_path: PathBuf,
    clap_path: PathBuf,
    worker_path: PathBuf,
}

impl SfzClapRenderer {
    /// SFZ を検証し、`sfizz.clap` とワーカーを解決して作る。
    pub fn new(sfz_path: impl AsRef<Path>) -> Result<Self> {
        // 空 SFZ・不在 SFZ の明示エラーをレンダラ解決より優先する。
        let sfz_path = validate_sfz_path(sfz_path.as_ref())?;
        Self::new_with_paths(sfz_path, resolve_sfizz_clap()?, resolve_clap_worker()?)
    }

    /// パスを明示して作る（テスト・独自配置用）。
    pub fn new_with_paths(
        sfz_path: impl AsRef<Path>,
        clap_path: impl AsRef<Path>,
        worker_path: impl AsRef<Path>,
    ) -> Result<Self> {
        let sfz_path = validate_sfz_path(sfz_path.as_ref())?;
        let (clap_path, worker_path) = (
            clap_path.as_ref().to_path_buf(),
            worker_path.as_ref().to_path_buf(),
        );
        if !clap_path.is_file() {
            return Err(EngineError::SfzRendererUnavailable(format!(
                "sfizz.clap not found at {} (set {SFIZZ_CLAP_ENV})",
                clap_path.display()
            )));
        }
        if !worker_path.is_file() {
            return Err(EngineError::SfzRendererUnavailable(format!(
                "kss-clap-worker not found at {} (set {CLAP_WORKER_ENV})",
                worker_path.display()
            )));
        }
        Ok(Self {
            sfz_path,
            clap_path,
            worker_path,
        })
    }

    /// 対象 SFZ（絶対パス）。
    pub fn sfz_path(&self) -> &Path {
        &self.sfz_path
    }

    /// MIDI イベント列を CLAP ワーカーでレンダする。
    pub fn render_events(
        &self,
        sample_rate: u32,
        channels: u16,
        events: &[MidiEvent],
        frames: u64,
    ) -> Result<(AudioBuffer, ClapRenderInfo)> {
        self.render_events_with_state(sample_rate, channels, events, frames, None)
    }

    /// 保存状態を与えて CLAP レンダする（状態復元）。
    pub fn render_events_with_state(
        &self,
        sample_rate: u32,
        channels: u16,
        events: &[MidiEvent],
        frames: u64,
        state_in: Option<&[u8]>,
    ) -> Result<(AudioBuffer, ClapRenderInfo)> {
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
            return Ok((
                AudioBuffer::new(sample_rate, channels, frames_usize)?,
                ClapRenderInfo {
                    latency_samples: 0,
                    state: None,
                },
            ));
        }
        let temp = TempWorkspace::create()?;
        let events_path = temp.dir.join("events.txt");
        let wav_path = temp.dir.join("render.wav");
        let state_in_path = temp.dir.join("state_in.bin");
        let state_out_path = temp.dir.join("state_out.bin");
        let mut text = String::new();
        for e in events {
            let frame = e.sample.get().max(0) as u64;
            match e.kind {
                MidiEventKind::NoteOn { note, velocity } => {
                    text.push_str(&format!("{frame} on {} {}\n", note & 0x7F, velocity.max(1)));
                }
                MidiEventKind::NoteOff { note } => {
                    text.push_str(&format!("{frame} off {} 0\n", note & 0x7F));
                }
            }
        }
        std::fs::write(&events_path, text.as_bytes()).map_err(|source| EngineError::Io {
            path: events_path.clone(),
            source,
        })?;
        let state_in_arg = match state_in {
            Some(bytes) => {
                std::fs::write(&state_in_path, bytes).map_err(|source| EngineError::Io {
                    path: state_in_path.clone(),
                    source,
                })?;
                state_in_path
            }
            None => PathBuf::from("-"),
        };
        let sfz_dir = self
            .sfz_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let output = Command::new(&self.worker_path)
            .current_dir(&sfz_dir)
            .arg(&self.clap_path)
            .arg(&self.sfz_path)
            .arg(&wav_path)
            .arg(sample_rate.to_string())
            .arg(frames.to_string())
            .arg(&events_path)
            .arg(&state_in_arg)
            .arg(&state_out_path)
            .output()
            .map_err(|e| {
                EngineError::SfzRendererUnavailable(format!(
                    "failed to launch {}: {e}",
                    self.worker_path.display()
                ))
            })?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let detail = stderr.trim();
            // クラッシュ（シグナル終了含む）はホストを巻き込まず明示エラーで返す。
            return Err(EngineError::SfzRenderFailed(format!(
                "kss-clap-worker exited with {}: {}",
                output.status,
                if detail.is_empty() {
                    "(no stderr)"
                } else {
                    // プラグインログで埋もれないよう末尾を優先する。
                    &detail[detail.len().saturating_sub(800)..]
                }
            )));
        }
        if !wav_path.is_file() {
            return Err(EngineError::SfzRenderFailed(format!(
                "kss-clap-worker did not write {}",
                wav_path.display()
            )));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut latency_samples = 0u32;
        for line in stdout.lines() {
            if let Some(v) = line.trim().strip_prefix("latency_samples=") {
                latency_samples = v.trim().parse().unwrap_or(0);
            }
        }
        let state = if state_out_path.is_file() {
            Some(
                std::fs::read(&state_out_path).map_err(|source| EngineError::Io {
                    path: state_out_path.clone(),
                    source,
                })?,
            )
        } else {
            None
        };
        let bytes = std::fs::read(&wav_path).map_err(|source| EngineError::Io {
            path: wav_path.clone(),
            source,
        })?;
        let rendered = decode_wav(&bytes).map_err(|e| {
            EngineError::SfzRenderFailed(format!("failed to decode CLAP worker output: {e}"))
        })?;
        if rendered.sample_rate() != sample_rate {
            return Err(EngineError::SfzRenderFailed(format!(
                "CLAP worker output sample rate {} does not match requested {sample_rate}",
                rendered.sample_rate()
            )));
        }
        let buffer = remix_to(&rendered, sample_rate, channels, frames_usize)?;
        Ok((
            buffer,
            ClapRenderInfo {
                latency_samples,
                state,
            },
        ))
    }
}

/// CLAP 経路を優先し、利用不可なら `sfizz_render` へフォールバックする
/// 統一レンダ。環境変数で明示指定されたパスが不正な場合はフォールバックせず
/// 明示エラーを返す。CLAP レンダ自体が失敗（不正 SFZ・クラッシュ等）し
/// `sfizz_render` が使える場合はそちらで再試行し、両方失敗なら CLAP の
/// エラーを返す。
pub fn render_sfz_offline_ex(
    sfz_path: impl AsRef<Path>,
    sample_rate: u32,
    channels: u16,
    events: &[MidiEvent],
    frames: u64,
) -> Result<SfzRenderOutcome> {
    let sfz_path = validate_sfz_path(sfz_path.as_ref())?;
    let explicit_bad_env = [&SFIZZ_CLAP_ENV, &CLAP_WORKER_ENV].iter().any(|env| {
        std::env::var_os(env).is_some_and(|v| {
            let p = PathBuf::from(v);
            p.as_os_str().is_empty() || !p.is_file()
        })
    });
    // CLAP 経路は解決できた場合のみ試行し、フォールバック構築は必要な場合だけ行う。
    let sfz_for_fallback = sfz_path.clone();
    render_unified(
        sample_rate,
        channels,
        events,
        frames,
        SfzClapRenderer::new(&sfz_path),
        || SfzRenderer::new(&sfz_for_fallback),
        explicit_bad_env,
    )
}

/// バックエンド選択の振り分け本体（T25 で検証可能に切り出し）。
///
/// - CLAP 解決成功＋レンダ成功 → CLAP バックエンド（レイテンシ・状態付き）。
/// - CLAP レンダ失敗 → `explicit_bad_env` でなければ `sfizz_render` へ
///   フォールバックし、両方失敗なら CLAP エラーを返す。
/// - CLAP 未解決 → `explicit_bad_env` ならその解決エラーをそのまま返し、
///   そうでなければ `sfizz_render` へフォールバックする（構築も失敗する
///   場合は両方の環境変数名を含む明示エラー）。
fn render_unified(
    sample_rate: u32,
    channels: u16,
    events: &[MidiEvent],
    frames: u64,
    clap_renderer: Result<SfzClapRenderer>,
    make_fallback: impl FnOnce() -> Result<SfzRenderer>,
    explicit_bad_env: bool,
) -> Result<SfzRenderOutcome> {
    match clap_renderer {
        Ok(renderer) => match renderer.render_events(sample_rate, channels, events, frames) {
            Ok((buffer, info)) => Ok(SfzRenderOutcome {
                buffer,
                backend: SfzBackend::Clap {
                    latency_samples: info.latency_samples,
                },
                state: info.state,
            }),
            Err(clap_err) => {
                if explicit_bad_env {
                    Err(clap_err)
                } else {
                    match make_fallback() {
                        Ok(fallback) => {
                            match fallback.render_events(sample_rate, channels, events, frames) {
                                Ok(buffer) => Ok(SfzRenderOutcome {
                                    buffer,
                                    backend: SfzBackend::SfizzRender,
                                    state: None,
                                }),
                                Err(_) => Err(clap_err),
                            }
                        }
                        Err(_) => Err(clap_err),
                    }
                }
            }
        },
        Err(err) => {
            if explicit_bad_env {
                return Err(err);
            }
            let renderer = make_fallback().map_err(|_| {
                EngineError::SfzRendererUnavailable(format!(
                    "no SFZ renderer available: set {SFIZZ_CLAP_ENV}+{CLAP_WORKER_ENV} \
                     (sfizz.clap + kss-clap-worker) or {SFIZZ_RENDER_ENV} (sfizz_render)"
                ))
            })?;
            // 検証済み SFZ へのフォールバック（SfzRenderer::new は再検証する）。
            let buffer = renderer.render_events(sample_rate, channels, events, frames)?;
            Ok(SfzRenderOutcome {
                buffer,
                backend: SfzBackend::SfizzRender,
                state: None,
            })
        }
    }
}

/// SFZ と MIDI イベント列から直接オフライン音声を生成するヘルパ。
pub fn render_sfz_offline(
    sfz_path: impl AsRef<Path>,
    sample_rate: u32,
    channels: u16,
    events: &[MidiEvent],
    frames: u64,
) -> Result<AudioBuffer> {
    Ok(render_sfz_offline_ex(sfz_path, sample_rate, channels, events, frames)?.buffer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::EngineError;
    use crate::render::reference_tone;
    use crate::wav::encode_wav_pcm16;

    fn fixture(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "kss-engine-sfz-unit-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let tone = reference_tone(48_000, 1, 24_000, 440.0).unwrap();
        std::fs::write(dir.join("tone.wav"), encode_wav_pcm16(&tone)).unwrap();
        let sfz = dir.join("instrument.sfz");
        std::fs::write(
            &sfz,
            "<region> sample=tone.wav lokey=0 hikey=127 pitch_keycenter=60\n",
        )
        .unwrap();
        // ワーカーは `/bin/false` を差し込むため、プラグイン実体は未ロード。
        let dummy_clap = dir.join("dummy.clap");
        std::fs::write(&dummy_clap, b"not a real plugin").unwrap();
        (dir, sfz, dummy_clap)
    }

    fn events() -> Vec<MidiEvent> {
        vec![
            MidiEvent {
                sample: kss_core::SamplePos(0),
                kind: MidiEventKind::NoteOn {
                    note: 60,
                    velocity: 100,
                },
            },
            MidiEvent {
                sample: kss_core::SamplePos(24_000),
                kind: MidiEventKind::NoteOff { note: 60 },
            },
        ]
    }

    /// クラッシュするワーカー（`/bin/false`）では CLAP レンダが明示エラーに
    /// なり、フォールバック構築も失敗すればその CLAP エラーが返る。
    /// ホストプロセスは巻き込まれない（このテスト自体がその証明）。
    #[test]
    fn unified_clap_crash_without_fallback_returns_clap_error() {
        let false_bin = PathBuf::from("/bin/false");
        if !false_bin.is_file() {
            eprintln!("SKIP unified_clap_crash_without_fallback: /bin/false unavailable");
            return;
        }
        let (dir, sfz, dummy_clap) = fixture("crash");
        let clap = SfzClapRenderer::new_with_paths(&sfz, &dummy_clap, &false_bin).unwrap();
        let err = render_unified(
            48_000,
            2,
            &events(),
            48_000,
            Ok(clap),
            || {
                Err(EngineError::SfzRendererUnavailable(
                    "no sfizz_render".into(),
                ))
            },
            false,
        )
        .unwrap_err();
        assert!(matches!(err, EngineError::SfzRenderFailed(_)), "{err}");
        assert!(err.to_string().contains("kss-clap-worker exited"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// CLAP クラッシュ時に実 `sfizz_render` があればそちらへフォールバックする。
    #[test]
    fn unified_clap_crash_falls_back_to_sfizz_render() {
        let false_bin = PathBuf::from("/bin/false");
        if !false_bin.is_file() {
            eprintln!("SKIP unified_clap_crash_falls_back: /bin/false unavailable");
            return;
        }
        let render_exe = match resolve_sfizz_render() {
            Ok(p) => p,
            Err(e) => {
                eprintln!("SKIP unified_clap_crash_falls_back: {e}");
                return;
            }
        };
        let (dir, sfz, dummy_clap) = fixture("fallback");
        let clap = SfzClapRenderer::new_with_paths(&sfz, &dummy_clap, &false_bin).unwrap();
        let sfz2 = sfz.clone();
        let outcome = render_unified(
            48_000,
            2,
            &events(),
            48_000,
            Ok(clap),
            || SfzRenderer::new_with_executable(&sfz2, &render_exe),
            false,
        )
        .expect("fallback to sfizz_render should render");
        assert_eq!(outcome.backend, SfzBackend::SfizzRender);
        assert!(outcome.state.is_none());
        assert!(
            !outcome.buffer.is_silent(),
            "fallback render must be non-silent"
        );
        assert!(
            outcome.buffer.peak() > 0.01,
            "peak {}",
            outcome.buffer.peak()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// CLAP 未解決＋フォールバック構築失敗は、両環境変数名を含む明示エラー。
    #[test]
    fn unified_both_unavailable_names_both_envs() {
        let err = render_unified(
            48_000,
            2,
            &events(),
            48_000,
            Err(EngineError::SfzRendererUnavailable(
                "sfizz.clap was not found".into(),
            )),
            || {
                Err(EngineError::SfzRendererUnavailable(
                    "sfizz_render was not found".into(),
                ))
            },
            false,
        )
        .unwrap_err();
        let text = err.to_string();
        assert!(text.contains(SFIZZ_CLAP_ENV), "{text}");
        assert!(text.contains(SFIZZ_RENDER_ENV), "{text}");
    }

    /// 環境変数で明示指定された CLAP が不正な場合はフォールバックせず、
    /// その解決エラーが返る（フォールバック構築は呼ばれない）。
    #[test]
    fn unified_explicit_bad_env_skips_fallback() {
        let err = render_unified(
            48_000,
            2,
            &events(),
            48_000,
            Err(EngineError::SfzRendererUnavailable(
                "explicit sentinel".into(),
            )),
            || panic!("fallback must not be constructed for explicit bad env"),
            true,
        )
        .unwrap_err();
        assert!(err.to_string().contains("explicit sentinel"), "{err}");
    }
}
