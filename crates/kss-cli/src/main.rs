//! Kernel Sound Studio ヘッドレスレンダ CLI（T4）。
//!
//! `kss-cli render` は WAV のトリム・フェード・ゲインと決定論的オフラインレンダを
//! 行う。`--input` を省略すると組み込みの決定的リファレンス音源（三角波）を
//! レンダするため、引数なしでも非無音の WAV と RMS／長さの証拠を出力できる。

use std::path::PathBuf;

use kss_core::hash::{sha256, to_hex};
use kss_engine::error::{EngineError, Result};
use kss_engine::{
    MidiEvent, MidiEventKind, ProcessParams, SfzRenderer, encode_wav_pcm16, read_wav_file,
    reference_tone, render_processed,
};

const USAGE: &str = "\
kss-cli — Kernel Sound Studio headless renderer

USAGE:
  kss-cli render [OPTIONS]
  kss-cli sfz-render --sfz <sfz> [OPTIONS]
  kss-cli --version

OPTIONS for render:
  --input <wav>          Input WAV. Omit to use the built-in deterministic tone.
  --output <wav>         Output WAV path (default: kss-render.wav)
  --trim-start <frames>  Non-destructive trim start in frames (default: 0)
  --trim-length <frames> Output length in frames (default: remaining input)
  --fade-in <frames>     Linear fade-in length in frames (default: 0)
  --fade-out <frames>    Linear fade-out length in frames (default: 0)
  --gain-db <db>         Gain in dB (default: 0)
  Tone options (only without --input):
  --sample-rate <hz>     Sample rate (default: 48000)
  --channels <n>         Channels, 1 or 2 (default: 2)
  --duration <frames>    Tone length in frames (default: 48000)
  --frequency <hz>       Tone frequency in Hz (default: 440)

OPTIONS for sfz-render (external sfizz_render; set KSS_SFIZZ_RENDER or PATH):
  --sfz <sfz>            SFZ instrument file (required)
  --output <wav>         Output WAV path (default: kss-sfz.wav)
  --frames <n>           Output length in frames (default: 48000)
  --sample-rate <hz>     Output sample rate (default: 48000)
  --note <0..127>        MIDI note number (default: 60)
  --velocity <1..127>    MIDI velocity (default: 100)
  --note-length <frames> Note-on duration in frames (default: frames/2)
  -h, --help             Show this help
";

#[derive(Debug, Clone)]
struct RenderArgs {
    input: Option<PathBuf>,
    output: PathBuf,
    trim_start: u64,
    trim_length: Option<u64>,
    fade_in: u64,
    fade_out: u64,
    gain_db: f64,
    sample_rate: u32,
    channels: u16,
    duration: usize,
    frequency: f64,
}

impl Default for RenderArgs {
    fn default() -> Self {
        Self {
            input: None,
            output: PathBuf::from("kss-render.wav"),
            trim_start: 0,
            trim_length: None,
            fade_in: 0,
            fade_out: 0,
            gain_db: 0.0,
            sample_rate: 48_000,
            channels: 2,
            duration: 48_000,
            frequency: 440.0,
        }
    }
}

fn invalid(msg: impl Into<String>) -> EngineError {
    EngineError::InvalidInput(msg.into())
}

fn parse_u64(flag: &str, value: &str) -> Result<u64> {
    value.parse::<u64>().map_err(|_| {
        invalid(format!(
            "{flag} expects a non-negative integer, got {value:?}"
        ))
    })
}

fn parse_render(mut args: impl Iterator<Item = String>) -> Result<Option<RenderArgs>> {
    let mut out = RenderArgs::default();
    while let Some(arg) = args.next() {
        if arg == "-h" || arg == "--help" {
            print!("{USAGE}");
            return Ok(None);
        }
        let (flag, inline_value) = match arg.split_once('=') {
            Some((f, v)) => (f.to_string(), Some(v.to_string())),
            None => (arg.clone(), None),
        };
        let mut value = || -> Result<String> {
            if let Some(v) = inline_value.clone() {
                return Ok(v);
            }
            args.next()
                .ok_or_else(|| invalid(format!("{flag} requires a value")))
        };
        match flag.as_str() {
            "--input" => out.input = Some(PathBuf::from(value()?)),
            "--output" => out.output = PathBuf::from(value()?),
            "--trim-start" => out.trim_start = parse_u64(&flag, &value()?)?,
            "--trim-length" => out.trim_length = Some(parse_u64(&flag, &value()?)?),
            "--fade-in" => out.fade_in = parse_u64(&flag, &value()?)?,
            "--fade-out" => out.fade_out = parse_u64(&flag, &value()?)?,
            "--gain-db" => {
                let v = value()?;
                out.gain_db = v
                    .parse::<f64>()
                    .map_err(|_| invalid(format!("--gain-db expects a number, got {v:?}")))?;
            }
            "--sample-rate" => {
                let v = parse_u64(&flag, &value()?)?;
                out.sample_rate = u32::try_from(v)
                    .map_err(|_| invalid("--sample-rate out of range".to_string()))?;
            }
            "--channels" => {
                let v = parse_u64(&flag, &value()?)?;
                out.channels =
                    u16::try_from(v).map_err(|_| invalid("--channels out of range".to_string()))?;
            }
            "--duration" => {
                let v = parse_u64(&flag, &value()?)?;
                out.duration = usize::try_from(v)
                    .map_err(|_| invalid("--duration out of range".to_string()))?;
            }
            "--frequency" => {
                let v = value()?;
                out.frequency = v
                    .parse::<f64>()
                    .map_err(|_| invalid(format!("--frequency expects a number, got {v:?}")))?;
            }
            other => return Err(invalid(format!("unknown option {other}"))),
        }
    }
    Ok(Some(out))
}

#[derive(Debug, Clone)]
struct SfzRenderArgs {
    sfz: PathBuf,
    output: PathBuf,
    frames: u64,
    sample_rate: u32,
    note: u8,
    velocity: u8,
    note_length: Option<u64>,
}

impl Default for SfzRenderArgs {
    fn default() -> Self {
        Self {
            sfz: PathBuf::new(),
            output: PathBuf::from("kss-sfz.wav"),
            frames: 48_000,
            sample_rate: 48_000,
            note: 60,
            velocity: 100,
            note_length: None,
        }
    }
}

fn parse_sfz_render(mut args: impl Iterator<Item = String>) -> Result<Option<SfzRenderArgs>> {
    let mut out = SfzRenderArgs::default();
    while let Some(arg) = args.next() {
        if arg == "-h" || arg == "--help" {
            print!("{USAGE}");
            return Ok(None);
        }
        let (flag, inline_value) = match arg.split_once('=') {
            Some((f, v)) => (f.to_string(), Some(v.to_string())),
            None => (arg.clone(), None),
        };
        let mut value = || -> Result<String> {
            if let Some(v) = inline_value.clone() {
                return Ok(v);
            }
            args.next()
                .ok_or_else(|| invalid(format!("{flag} requires a value")))
        };
        match flag.as_str() {
            "--sfz" => out.sfz = PathBuf::from(value()?),
            "--output" => out.output = PathBuf::from(value()?),
            "--frames" => out.frames = parse_u64(&flag, &value()?)?,
            "--sample-rate" => {
                let v = parse_u64(&flag, &value()?)?;
                out.sample_rate = u32::try_from(v)
                    .map_err(|_| invalid("--sample-rate out of range".to_string()))?;
            }
            "--note" => {
                let v = parse_u64(&flag, &value()?)?;
                out.note = u8::try_from(v)
                    .map_err(|_| invalid("--note must be in 0..=127".to_string()))?;
                if out.note > 127 {
                    return Err(invalid("--note must be in 0..=127".to_string()));
                }
            }
            "--velocity" => {
                let v = parse_u64(&flag, &value()?)?;
                out.velocity = u8::try_from(v)
                    .map_err(|_| invalid("--velocity must be in 1..=127".to_string()))?;
                if out.velocity == 0 || out.velocity > 127 {
                    return Err(invalid("--velocity must be in 1..=127".to_string()));
                }
            }
            "--note-length" => out.note_length = Some(parse_u64(&flag, &value()?)?),
            other => return Err(invalid(format!("unknown option {other}"))),
        }
    }
    Ok(Some(out))
}

fn render_sfz(args: SfzRenderArgs) -> Result<()> {
    let renderer = SfzRenderer::new(&args.sfz)?;
    let note_off = args.note_length.unwrap_or(args.frames / 2);
    let events = vec![
        MidiEvent {
            sample: kss_core::SamplePos(0),
            kind: MidiEventKind::NoteOn {
                note: args.note,
                velocity: args.velocity,
            },
        },
        MidiEvent {
            sample: kss_core::SamplePos(note_off.min(i64::MAX as u64) as i64),
            kind: MidiEventKind::NoteOff { note: args.note },
        },
    ];
    let rendered = renderer.render_events(args.sample_rate, 2, &events, args.frames)?;
    let bytes = encode_wav_pcm16(&rendered);
    std::fs::write(&args.output, &bytes).map_err(|source| EngineError::Io {
        path: args.output.clone(),
        source,
    })?;
    println!(
        "output={} frames={} sample_rate={} channels={} peak={:.6} rms={:.6} bytes={} sha256={}",
        args.output.display(),
        rendered.frames(),
        rendered.sample_rate(),
        rendered.channels(),
        rendered.peak(),
        rendered.rms(),
        bytes.len(),
        to_hex(&sha256(&bytes)),
    );
    Ok(())
}

fn render(args: RenderArgs) -> Result<()> {
    let source = if let Some(input) = &args.input {
        read_wav_file(input)?
    } else {
        reference_tone(
            args.sample_rate,
            args.channels,
            args.duration,
            args.frequency,
        )?
    };
    let params = ProcessParams {
        offset_frames: args.trim_start,
        length_frames: args.trim_length,
        fade_in_frames: args.fade_in,
        fade_out_frames: args.fade_out,
        gain_db: args.gain_db,
    };
    let rendered = render_processed(&source, &params)?;
    let bytes = encode_wav_pcm16(&rendered);
    std::fs::write(&args.output, &bytes).map_err(|source| EngineError::Io {
        path: args.output.clone(),
        source,
    })?;
    println!(
        "output={} frames={} sample_rate={} channels={} peak={:.6} rms={:.6} bytes={} sha256={}",
        args.output.display(),
        rendered.frames(),
        rendered.sample_rate(),
        rendered.channels(),
        rendered.peak(),
        rendered.rms(),
        bytes.len(),
        to_hex(&sha256(&bytes)),
    );
    Ok(())
}

fn run() -> Result<()> {
    let mut args = std::env::args().skip(1).peekable();
    let Some(cmd) = args.next() else {
        print!("{USAGE}");
        return Err(invalid("missing command (expected `render`)"));
    };
    match cmd.as_str() {
        "--version" | "-V" => {
            println!(
                "kss-cli {} (kss-engine {})",
                env!("CARGO_PKG_VERSION"),
                kss_core::APP_NAME
            );
            Ok(())
        }
        "help" | "--help" | "-h" => {
            print!("{USAGE}");
            Ok(())
        }
        "render" => {
            if let Some(parsed) = parse_render(args)? {
                render(parsed)?;
            }
            Ok(())
        }
        "sfz-render" => {
            if let Some(parsed) = parse_sfz_render(args)? {
                render_sfz(parsed)?;
            }
            Ok(())
        }
        other => Err(invalid(format!(
            "unknown command {other:?} (expected `render` or `sfz-render`)"
        ))),
    }
}

fn main() {
    if let Err(err) = run() {
        eprintln!("kss-cli: {err}");
        std::process::exit(1);
    }
}
