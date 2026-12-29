//! 音MAD 音声 MVP のヘッドレスモデル（kss-mad）。
//!
//! スライス（[`MadSlice`] / 別名 [`AudioSlice`]）、8 パッド、16 ステップパターン、
//! 選択状態、コマンド型操作と最大 128 件の Undo/Redo、版付き JSON
//! （`daw_settings.mad`）の往復検証、決定論的 DSP と WAV 書出を提供する。
//!
//! 仕様: `docs/mad-audio-spec.md`、決定: ADR-0012。

pub mod audio;
pub mod error;
pub mod model;
pub mod project;
pub mod render;
pub mod state;

pub use audio::{
    FrameRange, MAD_MAX_LOOPS, OLA_FACTOR_MAX, OLA_FACTOR_MIN, OLA_FRAME, OLA_HOP,
    SilenceDetectParams, decode_media_bytes, detect_silent_ranges, ola_stretch,
    render_pattern_audio, render_slice_audio, resample_linear,
};
pub use error::{MadError, Result};
pub use model::{
    AudioSlice, AudioSliceId, MAD_BPM_MAX, MAD_BPM_MIN, MAD_DEFAULT_BPM, MAD_DEFAULT_VELOCITY,
    MAD_GAIN_DB_MAX, MAD_GAIN_DB_MIN, MAD_PADS, MAD_PATTERN_STEPS, MAD_PITCH_MAX, MAD_PITCH_MIN,
    MAD_SLICE_NAME_MAX_CHARS, MAD_STRETCH_MAX, MAD_STRETCH_MIN, MAD_VELOCITY_MAX, MAD_VELOCITY_MIN,
    MadPattern, MadSlice, MadSliceUpdate, MadStep, MadStepUpdate, SliceId, SliceUpdate, StepUpdate,
    validate_pattern, validate_slice, validate_slice_id, validate_slice_name, validate_state,
    validate_step,
};
pub use project::{
    MAD_SCHEMA_VERSION, mad_from_json, mad_from_json_str, mad_to_json, mad_to_json_string,
};
pub use render::{export_pattern_wav, render_pattern, render_slice, render_slice_source};
pub use state::{MAD_HISTORY_LIMIT, MadState};
