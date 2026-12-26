//! ヘッドレス譜面モデル（kss-score-model）。
//!
//! パート／段（スタッフ）／小節／声部、音符／休符／和音、付点、基本連符（3連符を含む）、
//! タイ、ビーム、臨時記号、調号／拍子、歌詞、基本強弱／アーティキュレーション、
//! スラー、テンポ指示、リピート小節線を安定 ID とコマンド Undo/Redo で保持する。
//! 時間・テンポは kss-core の [`TempoMap`] を共有し、再生イベント変換は [`playback`] が担う。
//!
//! MusicXML の入出力は `kss-score-xml` 側がこのモデルへ写像する。

pub mod command;
pub mod error;
pub mod model;
pub mod playback;
pub mod project;

pub use command::{ScoreCommand, ScoreEditor, ScoreHistory};
pub use error::{Result, ScoreError};
pub use model::{
    Accidental, Articulation, Barline, BarlineKind, BeamKind, BeamMark, Clef, Direction,
    DirectionId, DirectionKind, Dynamic, KeyMode, KeySignature, Lyric, Measure, MeasureId,
    NoteType, Part, PartGroup, PartId, Repeat, RepeatDirection, Score, ScoreElementKind, ScoreNote,
    ScoreNoteId, ScoreNoteInit, SlurKind, SlurMark, StaffAttributes, StaffAttributesId, Stem, Step,
    TimeModification, TupletKind, TupletMark, written_ticks,
};
pub use playback::{PlaybackEvent, PlaybackEventKind, PlaybackNote};

/// kss-core の分解能（1 四分音符あたりのティック数）の再輸出。
pub use kss_core::PPQ;
