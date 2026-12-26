//! Kernel Sound Studio 共通エンジン（ヘッドレス、GPUI 非依存）。
//!
//! T4 の範囲:
//! - 外部クレートなしの WAV デコード／PCM16 エンコード（[`wav`]）
//! - 非破壊のトリム・フェード・ゲインと決定論的オフラインレンダ（[`render`]）
//! - MIDI イベント列とテンポマップ変換（[`midi`]、コアの [`kss_core::TempoMap`]）
//! - サンプル正確なトランスポート（[`transport`]）
//! - ドキュメントのオフラインレンダとバッファ再生経路（[`engine`]）
//!
//! リアルタイム音声スレッドでは呼び出し側が出力バッファを用意し、
//! [`engine::Playback::process_block`] へ渡す。重いデコードや解析はここでは行わない。

/// `usize` の割り切れる判定（古い rustc でも動くようヘルパー化）。
#[allow(clippy::manual_is_multiple_of)]
pub(crate) fn is_multiple_of(value: usize, divisor: usize) -> bool {
    value % divisor == 0
}

pub mod audio;
pub mod engine;
pub mod error;
pub mod midi;
pub mod render;
pub mod sfz;
pub mod transport;
pub mod wav;

pub use audio::AudioBuffer;
pub use engine::{Engine, Playback};
pub use error::{EngineError, Result};
pub use midi::{MidiEvent, MidiEventKind, MidiSynth, midi_events_from_document};
pub use render::{ProcessParams, db_to_linear, fade_gain, reference_tone, render_processed};
pub use sfz::{
    CLAP_WORKER_ENV, ClapRenderInfo, SFIZZ_CLAP_ENV, SFIZZ_RENDER_ENV, SfzBackend, SfzClapRenderer,
    SfzRenderOutcome, SfzRenderer, build_smf, render_sfz_offline, render_sfz_offline_ex,
    resolve_clap_worker, resolve_sfizz_clap, resolve_sfizz_render, validate_sfz_path,
};
pub use transport::Transport;
pub use wav::{decode_wav, encode_wav_pcm16, quantize_pcm16, read_wav_file, write_wav_file_pcm16};
