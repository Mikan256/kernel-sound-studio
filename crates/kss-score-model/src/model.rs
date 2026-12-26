//! ヘッドレス譜面モデル。
//!
//! 構造は MusicXML の part（パート）/ measure（小節）/ staff（段）/ voice（声部）を
//! 正とし、それぞれ安定 ID と版（`version`）を持つ。変更は `command` モジュール経由のみ。
//! 音符・休符は小節内オフセット（ティック）で持ち、絶対位置は小節の累積長から求める。
//! 時間・テンポは kss-core の [`TempoMap`]（[`PPQ`] ティック）をそのまま使う。

use std::cell::Cell;
use std::collections::BTreeMap;

use kss_core::{MicroBpm, PPQ, TempoMap, TimeSignature};

use crate::error::{Result, ScoreError};

macro_rules! id_type {
    ($name:ident, $doc:expr) => {
        #[doc = $doc]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(pub u64);

        impl $name {
            /// テンポラリ／テスト用の生値コンストラクタ（通常は Score のアロケータを使う）。
            pub const fn from_raw(v: u64) -> Self {
                $name(v)
            }
            /// 内部の生値を返す。
            pub const fn as_u64(self) -> u64 {
                self.0
            }
        }
    };
}

id_type!(PartId, "パート ID。");
id_type!(MeasureId, "小節 ID。");
id_type!(ScoreNoteId, "音符／休符 ID。");
id_type!(DirectionId, "指示（強弱・テンポ・言葉等）ID。");
id_type!(
    StaffAttributesId,
    "スタッフ属性（調号・拍子・音部記号等）ID。"
);

/// 音名（変化記号・オクターブを除く）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Step {
    C,
    D,
    E,
    F,
    G,
    A,
    B,
}

impl Step {
    /// C=0 を基点とする半音数。
    pub const fn semitone(self) -> i32 {
        match self {
            Step::C => 0,
            Step::D => 2,
            Step::E => 4,
            Step::F => 5,
            Step::G => 7,
            Step::A => 9,
            Step::B => 11,
        }
    }
    /// MusicXML の文字列。
    pub const fn as_str(self) -> &'static str {
        match self {
            Step::C => "C",
            Step::D => "D",
            Step::E => "E",
            Step::F => "F",
            Step::G => "G",
            Step::A => "A",
            Step::B => "B",
        }
    }
    /// 文字列から変換する。
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Result<Self> {
        Ok(match s.trim() {
            "C" => Step::C,
            "D" => Step::D,
            "E" => Step::E,
            "F" => Step::F,
            "G" => Step::G,
            "A" => Step::A,
            "B" => Step::B,
            other => {
                return Err(ScoreError::InvalidNote(format!(
                    "invalid pitch step {other:?}"
                )));
            }
        })
    }
}

/// 音符タイプ（<type>）。None は全小節休符などタイプを持たない要素を表す。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoteType {
    Long,
    Breve,
    Whole,
    Half,
    Quarter,
    Eighth,
    Sixteenth,
    ThirtySecond,
    SixtyFourth,
    OneTwentyEighth,
    TwoFiftySixth,
}

impl NoteType {
    /// MusicXML の表記。
    pub const fn as_str(self) -> &'static str {
        match self {
            NoteType::Long => "long",
            NoteType::Breve => "breve",
            NoteType::Whole => "whole",
            NoteType::Half => "half",
            NoteType::Quarter => "quarter",
            NoteType::Eighth => "eighth",
            NoteType::Sixteenth => "16th",
            NoteType::ThirtySecond => "32nd",
            NoteType::SixtyFourth => "64th",
            NoteType::OneTwentyEighth => "128th",
            NoteType::TwoFiftySixth => "256th",
        }
    }
    /// 文字列から変換する。
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Result<Self> {
        Ok(match s.trim() {
            "long" => NoteType::Long,
            "breve" => NoteType::Breve,
            "whole" => NoteType::Whole,
            "half" => NoteType::Half,
            "quarter" => NoteType::Quarter,
            "eighth" => NoteType::Eighth,
            "16th" => NoteType::Sixteenth,
            "32nd" => NoteType::ThirtySecond,
            "64th" => NoteType::SixtyFourth,
            "128th" => NoteType::OneTwentyEighth,
            "256th" => NoteType::TwoFiftySixth,
            other => {
                return Err(ScoreError::InvalidNote(format!(
                    "invalid note type {other:?}"
                )));
            }
        })
    }
    /// 付点・連符なしの基本長（ティック）。
    pub const fn base_ticks(self) -> i64 {
        match self {
            NoteType::Long => PPQ * 16,
            NoteType::Breve => PPQ * 8,
            NoteType::Whole => PPQ * 4,
            NoteType::Half => PPQ * 2,
            NoteType::Quarter => PPQ,
            NoteType::Eighth => PPQ / 2,
            NoteType::Sixteenth => PPQ / 4,
            NoteType::ThirtySecond => PPQ / 8,
            NoteType::SixtyFourth => PPQ / 16,
            NoteType::OneTwentyEighth => PPQ / 32,
            NoteType::TwoFiftySixth => PPQ / 64,
        }
    }
}

/// 連符の時間修正（<time-modification>）。例: 3連符なら actual=3, normal=2。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TimeModification {
    pub actual_notes: u32,
    pub normal_notes: u32,
}

/// <notations><tuplet> の記号。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TupletKind {
    Start,
    Stop,
    Continue,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TupletMark {
    pub kind: TupletKind,
    pub number: u32,
    pub bracket: Option<bool>,
    /// show-number 属性の生値（"actual" / "both" / "none" 等）を保持する。
    pub show_number: Option<String>,
    pub actual_notes: Option<u32>,
    pub normal_notes: Option<u32>,
}

/// 表記上の音価（ティック）。付点は (2^(n+1)-1)/2^n 倍、連符は normal/actual 倍。
/// 端数は切り捨てず、割り切れない組み合わせはエラーにする。
pub fn written_ticks(
    note_type: NoteType,
    dots: u8,
    time_modification: Option<TimeModification>,
) -> Result<i64> {
    if dots > 8 {
        return Err(ScoreError::InvalidNote(format!("dots {dots} is too large")));
    }
    let base = note_type.base_ticks() as i128;
    // 付点因子: (2^(dots+1)-1) / 2^dots
    let num_factor = (1i128 << ((dots as u32) + 1)) - 1;
    let den_factor = 1i128 << (dots as u32);
    let mut num = base * num_factor;
    let mut den = den_factor;
    if let Some(tm) = time_modification {
        if tm.actual_notes == 0 || tm.normal_notes == 0 {
            return Err(ScoreError::InvalidNote(
                "tuplet actual/normal notes must be positive".into(),
            ));
        }
        num *= tm.normal_notes as i128;
        den *= tm.actual_notes as i128;
    }
    if num % den != 0 {
        return Err(ScoreError::InvalidNote(format!(
            "written duration is not an integral number of ticks ({num}/{den})"
        )));
    }
    Ok((num / den) as i64)
}

/// 臨時記号（<accidental> の値）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Accidental {
    Sharp,
    Natural,
    Flat,
    DoubleSharp,
    SharpSharp,
    FlatFlat,
    NaturalSharp,
    NaturalFlat,
    QuarterFlat,
    QuarterSharp,
    ThreeQuartersFlat,
    ThreeQuartersSharp,
    SharpDown,
    SharpUp,
    NaturalDown,
    NaturalUp,
    FlatDown,
    FlatUp,
    TripleSharp,
    TripleFlat,
    Other,
}

impl Accidental {
    pub const fn as_str(self) -> &'static str {
        match self {
            Accidental::Sharp => "sharp",
            Accidental::Natural => "natural",
            Accidental::Flat => "flat",
            Accidental::DoubleSharp => "double-sharp",
            Accidental::SharpSharp => "sharp-sharp",
            Accidental::FlatFlat => "flat-flat",
            Accidental::NaturalSharp => "natural-sharp",
            Accidental::NaturalFlat => "natural-flat",
            Accidental::QuarterFlat => "quarter-flat",
            Accidental::QuarterSharp => "quarter-sharp",
            Accidental::ThreeQuartersFlat => "three-quarters-flat",
            Accidental::ThreeQuartersSharp => "three-quarters-sharp",
            Accidental::SharpDown => "sharp-down",
            Accidental::SharpUp => "sharp-up",
            Accidental::NaturalDown => "natural-down",
            Accidental::NaturalUp => "natural-up",
            Accidental::FlatDown => "flat-down",
            Accidental::FlatUp => "flat-up",
            Accidental::TripleSharp => "triple-sharp",
            Accidental::TripleFlat => "triple-flat",
            Accidental::Other => "sharp-down",
        }
    }
    /// 文字列から変換する。未知の値は Other とし、元の文字列は保持しない
    /// （MusicXML 取込側で警告として記録される）。
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Self {
        match s.trim() {
            "sharp" => Accidental::Sharp,
            "natural" => Accidental::Natural,
            "flat" => Accidental::Flat,
            "double-sharp" => Accidental::DoubleSharp,
            "sharp-sharp" => Accidental::SharpSharp,
            "flat-flat" => Accidental::FlatFlat,
            "natural-sharp" => Accidental::NaturalSharp,
            "natural-flat" => Accidental::NaturalFlat,
            "quarter-flat" => Accidental::QuarterFlat,
            "quarter-sharp" => Accidental::QuarterSharp,
            "three-quarters-flat" => Accidental::ThreeQuartersFlat,
            "three-quarters-sharp" => Accidental::ThreeQuartersSharp,
            "sharp-down" => Accidental::SharpDown,
            "sharp-up" => Accidental::SharpUp,
            "natural-down" => Accidental::NaturalDown,
            "natural-up" => Accidental::NaturalUp,
            "flat-down" => Accidental::FlatDown,
            "flat-up" => Accidental::FlatUp,
            "triple-sharp" => Accidental::TripleSharp,
            "triple-flat" => Accidental::TripleFlat,
            _ => Accidental::Other,
        }
    }
}

/// ビーム記号の種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BeamKind {
    Begin,
    Continue,
    End,
    ForwardHook,
    BackwardHook,
}

impl BeamKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            BeamKind::Begin => "begin",
            BeamKind::Continue => "continue",
            BeamKind::End => "end",
            BeamKind::ForwardHook => "forward hook",
            BeamKind::BackwardHook => "backward hook",
        }
    }
}

/// 1 本のビーム（レベルつき）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BeamMark {
    pub number: u32,
    pub kind: BeamKind,
}

/// スラーの開始・終了・継続。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SlurKind {
    Start,
    Stop,
    Continue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SlurMark {
    pub number: u32,
    pub kind: SlurKind,
}

/// 基本アーティキュレーション。未知要素は Other に要素名を保持して往復させる。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Articulation {
    Accent,
    StrongAccent,
    Staccato,
    Tenuto,
    DetachedLegato,
    Staccatissimo,
    Spiccato,
    BreathMark,
    Caesura,
    Stress,
    Unstress,
    SoftAccent,
    Marcato,
    Other(String),
}

impl Articulation {
    pub fn as_str(&self) -> &str {
        match self {
            Articulation::Accent => "accent",
            Articulation::StrongAccent => "strong-accent",
            Articulation::Staccato => "staccato",
            Articulation::Tenuto => "tenuto",
            Articulation::DetachedLegato => "detached-legato",
            Articulation::Staccatissimo => "staccatissimo",
            Articulation::Spiccato => "spiccato",
            Articulation::BreathMark => "breath-mark",
            Articulation::Caesura => "caesura",
            Articulation::Stress => "stress",
            Articulation::Unstress => "unstress",
            Articulation::SoftAccent => "soft-accent",
            Articulation::Marcato => "marcato",
            Articulation::Other(s) => s.as_str(),
        }
    }
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Self {
        match s.trim() {
            "accent" => Articulation::Accent,
            "strong-accent" => Articulation::StrongAccent,
            "staccato" => Articulation::Staccato,
            "tenuto" => Articulation::Tenuto,
            "detached-legato" => Articulation::DetachedLegato,
            "staccatissimo" => Articulation::Staccatissimo,
            "spiccato" => Articulation::Spiccato,
            "breath-mark" => Articulation::BreathMark,
            "caesura" => Articulation::Caesura,
            "stress" => Articulation::Stress,
            "unstress" => Articulation::Unstress,
            "soft-accent" => Articulation::SoftAccent,
            "marcato" => Articulation::Marcato,
            other => Articulation::Other(other.to_string()),
        }
    }
}

/// 歌詞（1 音符に対する 1 行分）。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Lyric {
    /// number 属性（連番・名称）。無ければ None。
    pub number: Option<String>,
    /// syllabic 属性（single/begin/middle/end）を生値で保持する。
    pub syllabic: Option<String>,
    pub text: String,
}

/// 符幹方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stem {
    Up,
    Down,
    Double,
    None,
}

impl Stem {
    pub const fn as_str(self) -> &'static str {
        match self {
            Stem::Up => "up",
            Stem::Down => "down",
            Stem::Double => "double",
            Stem::None => "none",
        }
    }
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Option<Self> {
        Some(match s.trim() {
            "up" => Stem::Up,
            "down" => Stem::Down,
            "double" => Stem::Double,
            "none" => Stem::None,
            _ => return None,
        })
    }
}

/// 音符／休符の中身。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScoreElementKind {
    Note {
        step: Step,
        /// 変化量をセント（半音×100）で保持する（例: ♭ = -100、半シャープ = 50）。
        alter_centi: i32,
        octave: i32,
        accidental: Option<Accidental>,
    },
    Rest,
}

impl ScoreElementKind {
    /// MIDI ノート番号。休符は None。範囲外は呼び出し側で検証する。
    pub fn midi_pitch(self) -> Option<i32> {
        match self {
            ScoreElementKind::Rest => None,
            ScoreElementKind::Note {
                step,
                alter_centi,
                octave,
                ..
            } => {
                let base = (octave + 1) * 12 + step.semitone();
                // セント → 半音は最も近い整数へ（四捨五入は環境非依存に実装）。
                let semi = (alter_centi as i64 + if alter_centi >= 0 { 50 } else { -50 }) / 100;
                Some(base + semi as i32)
            }
        }
    }
}

/// 音符／休符 1 件。
#[derive(Debug, Clone, PartialEq)]
pub struct ScoreNote {
    id: ScoreNoteId,
    measure_id: MeasureId,
    /// 段（スタッフ番号、1 始まり）。
    staff: u32,
    /// 声部番号（1 始まり）。
    voice: u32,
    /// 小節内オフセット（ティック、0 以上）。
    offset_ticks: i64,
    /// 実際の音価（ティック、正）。付点・連符込み。
    duration_ticks: i64,
    /// 和音の 2 音目以降（<chord/>）。
    is_chord_tone: bool,
    kind: ScoreElementKind,
    note_type: Option<NoteType>,
    dots: u8,
    time_modification: Option<TimeModification>,
    tuplet_marks: Vec<TupletMark>,
    tie_start: bool,
    tie_stop: bool,
    beams: Vec<BeamMark>,
    slurs: Vec<SlurMark>,
    articulations: Vec<Articulation>,
    lyrics: Vec<Lyric>,
    stem: Option<Stem>,
    version: u64,
}

/// ScoreNote の構築用プレーン構造（フィールドの公開は構築時のみ）。
#[derive(Debug, Clone, Default)]
pub struct ScoreNoteInit {
    pub measure_id: Option<MeasureId>,
    pub staff: u32,
    pub voice: u32,
    pub offset_ticks: i64,
    pub duration_ticks: i64,
    pub is_chord_tone: bool,
    pub kind: Option<ScoreElementKind>,
    pub note_type: Option<NoteType>,
    pub dots: u8,
    pub time_modification: Option<TimeModification>,
    pub tuplet_marks: Vec<TupletMark>,
    pub tie_start: bool,
    pub tie_stop: bool,
    pub beams: Vec<BeamMark>,
    pub slurs: Vec<SlurMark>,
    pub articulations: Vec<Articulation>,
    pub lyrics: Vec<Lyric>,
    pub stem: Option<Stem>,
}

impl ScoreNote {
    /// 検証つきで作る（version = 1）。
    pub fn new(id: ScoreNoteId, init: ScoreNoteInit) -> Result<Self> {
        let measure_id = init
            .measure_id
            .ok_or_else(|| ScoreError::InvalidNote("measure_id is required".into()))?;
        let kind = init
            .kind
            .ok_or_else(|| ScoreError::InvalidNote("kind (note/rest) is required".into()))?;
        let staff = if init.staff == 0 { 1 } else { init.staff };
        let voice = if init.voice == 0 { 1 } else { init.voice };
        validate_score_note_params(init.duration_ticks, init.offset_ticks, kind)?;
        Ok(ScoreNote {
            id,
            measure_id,
            staff,
            voice,
            offset_ticks: init.offset_ticks,
            duration_ticks: init.duration_ticks,
            is_chord_tone: init.is_chord_tone,
            kind,
            note_type: init.note_type,
            dots: init.dots,
            time_modification: init.time_modification,
            tuplet_marks: init.tuplet_marks,
            tie_start: init.tie_start,
            tie_stop: init.tie_stop,
            beams: init.beams,
            slurs: init.slurs,
            articulations: init.articulations,
            lyrics: init.lyrics,
            stem: init.stem,
            version: 1,
        })
    }

    pub fn id(&self) -> ScoreNoteId {
        self.id
    }
    pub fn measure_id(&self) -> MeasureId {
        self.measure_id
    }
    pub fn staff(&self) -> u32 {
        self.staff
    }
    pub fn voice(&self) -> u32 {
        self.voice
    }
    pub fn offset_ticks(&self) -> i64 {
        self.offset_ticks
    }
    pub fn duration_ticks(&self) -> i64 {
        self.duration_ticks
    }
    pub fn is_chord_tone(&self) -> bool {
        self.is_chord_tone
    }
    pub fn kind(&self) -> ScoreElementKind {
        self.kind
    }
    pub fn is_rest(&self) -> bool {
        matches!(self.kind, ScoreElementKind::Rest)
    }
    /// MIDI ノート番号（休符は None）。
    pub fn midi_pitch(&self) -> Option<u8> {
        self.kind.midi_pitch().and_then(|p| u8::try_from(p).ok())
    }
    pub fn note_type(&self) -> Option<NoteType> {
        self.note_type
    }
    pub fn dots(&self) -> u8 {
        self.dots
    }
    pub fn time_modification(&self) -> Option<TimeModification> {
        self.time_modification
    }
    pub fn tuplet_marks(&self) -> &[TupletMark] {
        &self.tuplet_marks
    }
    pub fn tie_start(&self) -> bool {
        self.tie_start
    }
    pub fn tie_stop(&self) -> bool {
        self.tie_stop
    }
    pub fn beams(&self) -> &[BeamMark] {
        &self.beams
    }
    pub fn slurs(&self) -> &[SlurMark] {
        &self.slurs
    }
    pub fn articulations(&self) -> &[Articulation] {
        &self.articulations
    }
    pub fn lyrics(&self) -> &[Lyric] {
        &self.lyrics
    }
    pub fn stem(&self) -> Option<Stem> {
        self.stem
    }
    pub fn version(&self) -> u64 {
        self.version
    }
    /// 小節内での終端ティック。
    pub fn end_offset_ticks(&self) -> i64 {
        self.offset_ticks.saturating_add(self.duration_ticks)
    }
    /// 表記（type＋付点＋連符）から計算される音価。タイプが無い場合は None。
    pub fn written_ticks(&self) -> Option<i64> {
        self.note_type
            .map(|t| written_ticks(t, self.dots, self.time_modification))
            .transpose()
            .ok()
            .flatten()
    }

    pub(crate) fn set_version(&mut self, v: u64) {
        self.version = v;
    }
}

pub(crate) fn validate_score_note_params(
    duration_ticks: i64,
    offset_ticks: i64,
    kind: ScoreElementKind,
) -> Result<()> {
    if duration_ticks <= 0 {
        return Err(ScoreError::InvalidNote(format!(
            "duration_ticks must be positive, got {duration_ticks}"
        )));
    }
    if offset_ticks < 0 {
        return Err(ScoreError::InvalidNote(format!(
            "offset_ticks must be >= 0, got {offset_ticks}"
        )));
    }
    if let ScoreElementKind::Note {
        step,
        alter_centi,
        octave,
        ..
    } = kind
    {
        let _ = step;
        if !(-400..=400).contains(&alter_centi) {
            return Err(ScoreError::InvalidNote(format!(
                "alter_centi {alter_centi} out of range"
            )));
        }
        let midi = ScoreElementKind::Note {
            step,
            alter_centi,
            octave,
            accidental: None,
        }
        .midi_pitch()
        .unwrap_or(-1);
        if !(0..=127).contains(&midi) {
            return Err(ScoreError::InvalidNote(format!(
                "pitch {step:?} alter {alter_centi} octave {octave} is outside MIDI 0..=127"
            )));
        }
    }
    Ok(())
}

/// 強弱記号。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Dynamic {
    Ppppp,
    Pppp,
    Ppp,
    Pp,
    P,
    Mp,
    Mf,
    F,
    Ff,
    Fff,
    Ffff,
    Fffff,
    Sf,
    Sfz,
    Sff,
    Sfpp,
    Fp,
    Rf,
    Rfz,
    SfzP,
    N,
    Other(String),
}

impl Dynamic {
    pub fn as_str(&self) -> &str {
        match self {
            Dynamic::Ppppp => "ppppp",
            Dynamic::Pppp => "pppp",
            Dynamic::Ppp => "ppp",
            Dynamic::Pp => "pp",
            Dynamic::P => "p",
            Dynamic::Mp => "mp",
            Dynamic::Mf => "mf",
            Dynamic::F => "f",
            Dynamic::Ff => "ff",
            Dynamic::Fff => "fff",
            Dynamic::Ffff => "ffff",
            Dynamic::Fffff => "fffff",
            Dynamic::Sf => "sf",
            Dynamic::Sfz => "sfz",
            Dynamic::Sff => "sff",
            Dynamic::Sfpp => "sfpp",
            Dynamic::Fp => "fp",
            Dynamic::Rf => "rf",
            Dynamic::Rfz => "rfz",
            Dynamic::SfzP => "sfzp",
            Dynamic::N => "n",
            Dynamic::Other(s) => s.as_str(),
        }
    }
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Self {
        match s.trim() {
            "ppppp" => Dynamic::Ppppp,
            "pppp" => Dynamic::Pppp,
            "ppp" => Dynamic::Ppp,
            "pp" => Dynamic::Pp,
            "p" => Dynamic::P,
            "mp" => Dynamic::Mp,
            "mf" => Dynamic::Mf,
            "f" => Dynamic::F,
            "ff" => Dynamic::Ff,
            "fff" => Dynamic::Fff,
            "ffff" => Dynamic::Ffff,
            "fffff" => Dynamic::Fffff,
            "sf" => Dynamic::Sfz,
            "sfz" => Dynamic::Sfz,
            "sff" => Dynamic::Sff,
            "sfpp" => Dynamic::Sfpp,
            "fp" => Dynamic::Fp,
            "rf" => Dynamic::Rf,
            "rfz" => Dynamic::Rfz,
            "sfzp" => Dynamic::SfzP,
            "n" => Dynamic::N,
            other => Dynamic::Other(other.to_string()),
        }
    }
    /// 再生用ベース・ベロシティ（1..=127）。
    pub fn velocity(&self) -> u8 {
        match self {
            Dynamic::Ppppp => 16,
            Dynamic::Pppp => 24,
            Dynamic::Ppp => 32,
            Dynamic::Pp => 40,
            Dynamic::P => 56,
            Dynamic::Mp => 72,
            Dynamic::Mf => 88,
            Dynamic::F => 104,
            Dynamic::Ff => 120,
            Dynamic::Fff => 127,
            Dynamic::Ffff | Dynamic::Fffff => 127,
            Dynamic::Sf
            | Dynamic::Sfz
            | Dynamic::Sff
            | Dynamic::Sfpp
            | Dynamic::Fp
            | Dynamic::Rf
            | Dynamic::Rfz
            | Dynamic::SfzP => 112,
            Dynamic::N => 0,
            Dynamic::Other(_) => 80,
        }
    }
}

/// 小節内指示（direction）。
#[derive(Debug, Clone, PartialEq)]
pub enum DirectionKind {
    Dynamics(Dynamic),
    /// ヘアピン（クレシェンド／デクレシェンド）。type は "start"/"stop"/"continue"/"change"。
    Wedge {
        wedge_type: String,
        spread: Option<f64>,
    },
    Words(String),
    Rehearsal(String),
    /// メトロノーム記号。beat_unit は "quarter" 等の生値、per_minute_micro は
    /// 1 分あたりの回数×1_000_000。
    Metronome {
        beat_unit: String,
        dots: u8,
        per_minute_micro: i64,
    },
}

impl DirectionKind {
    /// クォーターノート換算の BPM（マイクロ BPM）。メトロノーム以外は None。
    pub fn tempo_micro_bpm(&self) -> Option<MicroBpm> {
        let DirectionKind::Metronome {
            beat_unit,
            dots,
            per_minute_micro,
        } = self
        else {
            return None;
        };
        let unit_ticks = match beat_unit.trim() {
            "long" => NoteType::Long.base_ticks(),
            "breve" => NoteType::Breve.base_ticks(),
            "whole" => NoteType::Whole.base_ticks(),
            "half" => NoteType::Half.base_ticks(),
            "quarter" => NoteType::Quarter.base_ticks(),
            "eighth" => NoteType::Eighth.base_ticks(),
            "16th" => NoteType::Sixteenth.base_ticks(),
            "32nd" => NoteType::ThirtySecond.base_ticks(),
            "64th" => NoteType::SixtyFourth.base_ticks(),
            "128th" => NoteType::OneTwentyEighth.base_ticks(),
            _ => return None,
        };
        let dotted = written_ticks(
            match beat_unit.trim() {
                "long" => NoteType::Long,
                "breve" => NoteType::Breve,
                "whole" => NoteType::Whole,
                "half" => NoteType::Half,
                "quarter" => NoteType::Quarter,
                "eighth" => NoteType::Eighth,
                "16th" => NoteType::Sixteenth,
                "32nd" => NoteType::ThirtySecond,
                "64th" => NoteType::SixtyFourth,
                "128th" => NoteType::OneTwentyEighth,
                _ => return None,
            },
            *dots,
            None,
        )
        .ok()?;
        let _ = unit_ticks;
        // quarter BPM = per_minute * dotted_ticks / PPQ
        let num = (*per_minute_micro as i128) * (dotted as i128);
        let den = PPQ as i128;
        let micro = (num + den / 2) / den;
        MicroBpm::new(micro as i64).ok()
    }
}

/// 小節内指示 1 件。
#[derive(Debug, Clone, PartialEq)]
pub struct Direction {
    id: DirectionId,
    measure_id: MeasureId,
    staff: u32,
    offset_ticks: i64,
    kind: DirectionKind,
    version: u64,
}

impl Direction {
    pub fn new(
        id: DirectionId,
        measure_id: MeasureId,
        staff: u32,
        offset_ticks: i64,
        kind: DirectionKind,
    ) -> Result<Self> {
        if offset_ticks < 0 {
            return Err(ScoreError::InvalidInput(format!(
                "direction offset_ticks must be >= 0, got {offset_ticks}"
            )));
        }
        if matches!(kind, DirectionKind::Metronome { per_minute_micro, .. } if per_minute_micro <= 0)
        {
            return Err(ScoreError::InvalidInput(
                "metronome per_minute must be positive".into(),
            ));
        }
        let staff = if staff == 0 { 1 } else { staff };
        Ok(Direction {
            id,
            measure_id,
            staff,
            offset_ticks,
            kind,
            version: 1,
        })
    }
    pub fn id(&self) -> DirectionId {
        self.id
    }
    pub fn measure_id(&self) -> MeasureId {
        self.measure_id
    }
    pub fn staff(&self) -> u32 {
        self.staff
    }
    pub fn offset_ticks(&self) -> i64 {
        self.offset_ticks
    }
    pub fn kind(&self) -> &DirectionKind {
        &self.kind
    }
    pub fn version(&self) -> u64 {
        self.version
    }
    pub(crate) fn set_version(&mut self, v: u64) {
        self.version = v;
    }
}

/// 調号のモード。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum KeyMode {
    Major,
    Minor,
    Dorian,
    Phrygian,
    Lydian,
    Mixolydian,
    Aeolian,
    Ionian,
    Locrian,
    None,
    Other(String),
}

impl KeyMode {
    pub fn as_str(&self) -> &str {
        match self {
            KeyMode::Major => "major",
            KeyMode::Minor => "minor",
            KeyMode::Dorian => "dorian",
            KeyMode::Phrygian => "phrygian",
            KeyMode::Lydian => "lydian",
            KeyMode::Mixolydian => "mixolydian",
            KeyMode::Aeolian => "aeolian",
            KeyMode::Ionian => "ionian",
            KeyMode::Locrian => "locrian",
            KeyMode::None => "none",
            KeyMode::Other(s) => s.as_str(),
        }
    }
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Self {
        match s.trim() {
            "major" => KeyMode::Major,
            "minor" => KeyMode::Minor,
            "dorian" => KeyMode::Dorian,
            "phrygian" => KeyMode::Phrygian,
            "lydian" => KeyMode::Lydian,
            "mixolydian" => KeyMode::Mixolydian,
            "aeolian" => KeyMode::Aeolian,
            "ionian" => KeyMode::Ionian,
            "locrian" => KeyMode::Locrian,
            "none" => KeyMode::None,
            other => KeyMode::Other(other.to_string()),
        }
    }
}

/// 調号。fifths はシャープ基点（Cメジャー=0、G=1、F=-1）。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KeySignature {
    pub fifths: i32,
    pub mode: Option<KeyMode>,
}

/// 音部記号（クレフ）。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Clef {
    pub sign: String,
    pub line: Option<i32>,
    pub clef_octave_change: i32,
}

/// 1 段分の属性（<attributes> の論理単位）。小節ごとに変更分だけを持つ。
#[derive(Debug, Clone, PartialEq)]
pub struct StaffAttributes {
    id: StaffAttributesId,
    measure_id: MeasureId,
    staff: u32,
    divisions: Option<u32>,
    key: Option<KeySignature>,
    time: Option<TimeSignature>,
    clefs: Vec<Clef>,
    /// <staves> の値（その小節で宣言された場合のみ）。
    staves: Option<u32>,
    version: u64,
}

impl StaffAttributes {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: StaffAttributesId,
        measure_id: MeasureId,
        staff: u32,
        divisions: Option<u32>,
        key: Option<KeySignature>,
        time: Option<TimeSignature>,
        clefs: Vec<Clef>,
        staves: Option<u32>,
    ) -> Result<Self> {
        if let Some(k) = &key {
            if !(-7..=7).contains(&k.fifths) {
                return Err(ScoreError::InvalidInput(format!(
                    "key fifths {} out of range -7..=7",
                    k.fifths
                )));
            }
            let _ = k.mode.as_ref();
        }
        if divisions == Some(0) {
            return Err(ScoreError::InvalidInput(
                "divisions must be positive".into(),
            ));
        }
        let staff = if staff == 0 { 1 } else { staff };
        Ok(StaffAttributes {
            id,
            measure_id,
            staff,
            divisions,
            key,
            time,
            clefs,
            staves,
            version: 1,
        })
    }
    pub fn id(&self) -> StaffAttributesId {
        self.id
    }
    pub fn measure_id(&self) -> MeasureId {
        self.measure_id
    }
    pub fn staff(&self) -> u32 {
        self.staff
    }
    pub fn divisions(&self) -> Option<u32> {
        self.divisions
    }
    pub fn key(&self) -> Option<&KeySignature> {
        self.key.as_ref()
    }
    pub fn time(&self) -> Option<TimeSignature> {
        self.time
    }
    pub fn clefs(&self) -> &[Clef] {
        &self.clefs
    }
    pub fn staves(&self) -> Option<u32> {
        self.staves
    }
    pub fn version(&self) -> u64 {
        self.version
    }
    pub(crate) fn set_version(&mut self, v: u64) {
        self.version = v;
    }
}

/// 小節線の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BarlineKind {
    Regular,
    LightLight,
    LightHeavy,
    HeavyLight,
    HeavyHeavy,
    Tick,
    Short,
    None,
    Dashed,
    Dotted,
    Hidden,
}

impl BarlineKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            BarlineKind::Regular => "regular",
            BarlineKind::LightLight => "light-light",
            BarlineKind::LightHeavy => "light-heavy",
            BarlineKind::HeavyLight => "heavy-light",
            BarlineKind::HeavyHeavy => "heavy-heavy",
            BarlineKind::Tick => "tick",
            BarlineKind::Short => "short",
            BarlineKind::None => "none",
            BarlineKind::Dashed => "dashed",
            BarlineKind::Dotted => "dotted",
            BarlineKind::Hidden => "hidden",
        }
    }
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Option<Self> {
        Some(match s.trim() {
            "regular" => BarlineKind::Regular,
            "light-light" => BarlineKind::LightLight,
            "light-heavy" => BarlineKind::LightHeavy,
            "heavy-light" => BarlineKind::HeavyLight,
            "heavy-heavy" => BarlineKind::HeavyHeavy,
            "tick" => BarlineKind::Tick,
            "short" => BarlineKind::Short,
            "none" => BarlineKind::None,
            "dashed" => BarlineKind::Dashed,
            "dotted" => BarlineKind::Dotted,
            "hidden" => BarlineKind::Hidden,
            _ => return None,
        })
    }
}

/// リピート指定（小節線内）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Repeat {
    pub direction: RepeatDirection,
    pub times: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RepeatDirection {
    Backward,
    Forward,
}

/// 小節線。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Barline {
    pub kind: BarlineKind,
    /// location 属性（"left"/"right"/"middle"）。None は既定の右側。
    pub location: Option<String>,
    pub repeat: Option<Repeat>,
}

/// パート。
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    id: PartId,
    /// MusicXML の id 属性（例: "P1"）。空なら書き出し時に採番する。
    xml_id: String,
    name: String,
    abbreviation: Option<String>,
    instrument_name: Option<String>,
    /// 段（スタッフ）数。1 以上。
    staff_count: u32,
    version: u64,
}

impl Part {
    pub fn new(
        id: PartId,
        xml_id: impl Into<String>,
        name: impl Into<String>,
        abbreviation: Option<String>,
        instrument_name: Option<String>,
        staff_count: u32,
    ) -> Result<Self> {
        if staff_count == 0 {
            return Err(ScoreError::InvalidInput(
                "staff_count must be positive".into(),
            ));
        }
        Ok(Part {
            id,
            xml_id: xml_id.into(),
            name: name.into(),
            abbreviation,
            instrument_name,
            staff_count,
            version: 1,
        })
    }
    pub fn id(&self) -> PartId {
        self.id
    }
    pub fn xml_id(&self) -> &str {
        &self.xml_id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn abbreviation(&self) -> Option<&str> {
        self.abbreviation.as_deref()
    }
    pub fn instrument_name(&self) -> Option<&str> {
        self.instrument_name.as_deref()
    }
    pub fn staff_count(&self) -> u32 {
        self.staff_count
    }
    pub fn version(&self) -> u64 {
        self.version
    }
    pub(crate) fn set_version(&mut self, v: u64) {
        self.version = v;
    }
}

/// MusicXML の `<part-group>`（パートを括弧・大括弧などで束ねるグループ）。
///
/// 入れ子や複数グループを保持する。範囲はパートの MusicXML ID
/// （`<score-part id="...">`）で表し、`start_part` から `end_part` までを含む。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartGroup {
    pub number: u32,
    /// `<group-symbol>` の生値（bracket / brace / square / line / none 等）。
    pub group_symbol: Option<String>,
    /// `<group-barline>` の生値。
    pub group_barline: Option<String>,
    pub group_name: Option<String>,
    pub group_abbreviation: Option<String>,
    /// グループ最初のパートの MusicXML ID。
    pub start_part: String,
    /// グループ最後のパートの MusicXML ID（含む）。
    pub end_part: String,
}

/// 小節。
#[derive(Debug, Clone, PartialEq)]
pub struct Measure {
    id: MeasureId,
    part_id: PartId,
    /// パート内順序（0 始まり）。パート間で同一順序が同時刻とみなされる。
    index: u32,
    /// MusicXML の number 属性を生値で保持する（例: "1", "5a"）。
    number: String,
    width: Option<f64>,
    implicit: Option<bool>,
    left_barline: Option<Barline>,
    right_barline: Option<Barline>,
    version: u64,
}

impl Measure {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: MeasureId,
        part_id: PartId,
        index: u32,
        number: impl Into<String>,
        width: Option<f64>,
        implicit: Option<bool>,
    ) -> Self {
        Measure {
            id,
            part_id,
            index,
            number: number.into(),
            width,
            implicit,
            left_barline: None,
            right_barline: None,
            version: 1,
        }
    }
    pub fn id(&self) -> MeasureId {
        self.id
    }
    pub fn part_id(&self) -> PartId {
        self.part_id
    }
    pub fn index(&self) -> u32 {
        self.index
    }
    pub fn number(&self) -> &str {
        &self.number
    }
    pub fn width(&self) -> Option<f64> {
        self.width
    }
    pub fn implicit(&self) -> Option<bool> {
        self.implicit
    }
    pub fn left_barline(&self) -> Option<&Barline> {
        self.left_barline.as_ref()
    }
    pub fn right_barline(&self) -> Option<&Barline> {
        self.right_barline.as_ref()
    }
    pub fn set_left_barline(&mut self, b: Option<Barline>) {
        self.left_barline = b;
    }
    pub fn set_right_barline(&mut self, b: Option<Barline>) {
        self.right_barline = b;
    }
    pub fn version(&self) -> u64 {
        self.version
    }
    pub(crate) fn set_version(&mut self, v: u64) {
        self.version = v;
    }
}

/// 譜面ドキュメント。
#[derive(Debug, Clone)]
pub struct Score {
    title: String,
    revision: u64,
    tempo_map: TempoMap,
    /// MusicXML の divisions（1 四分音符あたりの単位）の基準値。書き出し時に
    /// 音価が割り切れるよう必要なら 960 へ寄せる。
    divisions: u32,
    parts: BTreeMap<PartId, Part>,
    /// パートの表示順（part-list 順）。空なら `parts` の ID 順。
    part_order: Vec<PartId>,
    measures: BTreeMap<MeasureId, Measure>,
    notes: BTreeMap<ScoreNoteId, ScoreNote>,
    directions: BTreeMap<DirectionId, Direction>,
    attributes: BTreeMap<StaffAttributesId, StaffAttributes>,
    /// part-list の `<part-group>` 定義（出現順）。
    part_groups: Vec<PartGroup>,
    next_part: Cell<u64>,
    next_measure: Cell<u64>,
    next_note: Cell<u64>,
    next_direction: Cell<u64>,
    next_attributes: Cell<u64>,
}

impl Score {
    /// 空の譜面を作る。
    pub fn new(title: impl Into<String>, sample_rate: kss_core::SampleRate, bpm: MicroBpm) -> Self {
        Score {
            title: title.into(),
            revision: 0,
            tempo_map: TempoMap::new(sample_rate, bpm),
            divisions: PPQ as u32,
            parts: BTreeMap::new(),
            part_order: Vec::new(),
            measures: BTreeMap::new(),
            notes: BTreeMap::new(),
            directions: BTreeMap::new(),
            attributes: BTreeMap::new(),
            part_groups: Vec::new(),
            next_part: Cell::new(1),
            next_measure: Cell::new(1),
            next_note: Cell::new(1),
            next_direction: Cell::new(1),
            next_attributes: Cell::new(1),
        }
    }

    /// 取込結果などを一括で構築する（履歴には積まれない）。参照整合性を検証する。
    #[allow(clippy::too_many_arguments)]
    pub fn from_collections(
        title: impl Into<String>,
        tempo_map: TempoMap,
        divisions: u32,
        parts: Vec<Part>,
        measures: Vec<Measure>,
        notes: Vec<ScoreNote>,
        directions: Vec<Direction>,
        attributes: Vec<StaffAttributes>,
    ) -> Result<Self> {
        Self::from_collections_with_part_groups(
            title,
            tempo_map,
            divisions,
            parts,
            measures,
            notes,
            directions,
            attributes,
            Vec::new(),
        )
    }

    /// `<part-group>` も含めて一括構築する。
    #[allow(clippy::too_many_arguments)]
    pub fn from_collections_with_part_groups(
        title: impl Into<String>,
        tempo_map: TempoMap,
        divisions: u32,
        parts: Vec<Part>,
        measures: Vec<Measure>,
        notes: Vec<ScoreNote>,
        directions: Vec<Direction>,
        attributes: Vec<StaffAttributes>,
        part_groups: Vec<PartGroup>,
    ) -> Result<Self> {
        if divisions == 0 {
            return Err(ScoreError::InvalidInput(
                "divisions must be positive".into(),
            ));
        }
        let mut score = Score {
            title: title.into(),
            revision: 0,
            tempo_map,
            divisions,
            parts: BTreeMap::new(),
            part_order: Vec::new(),
            measures: BTreeMap::new(),
            notes: BTreeMap::new(),
            directions: BTreeMap::new(),
            attributes: BTreeMap::new(),
            part_groups,
            next_part: Cell::new(1),
            next_measure: Cell::new(1),
            next_note: Cell::new(1),
            next_direction: Cell::new(1),
            next_attributes: Cell::new(1),
        };
        let mut part_order_input = Vec::new();
        for p in parts {
            let pid = p.id();
            part_order_input.push(pid);
            if score.parts.insert(pid, p).is_some() {
                return Err(ScoreError::DuplicateId(format!(
                    "part {} duplicated",
                    pid.as_u64()
                )));
            }
        }
        score.part_order = part_order_input;
        for m in measures {
            if !score.parts.contains_key(&m.part_id) {
                return Err(ScoreError::PartNotFound(m.part_id));
            }
            let mid = m.id();
            if score.measures.insert(mid, m).is_some() {
                return Err(ScoreError::DuplicateId(format!(
                    "measure {} duplicated",
                    mid.as_u64()
                )));
            }
        }
        for n in notes {
            if !score.measures.contains_key(&n.measure_id) {
                return Err(ScoreError::MeasureNotFound(n.measure_id));
            }
            let nid = n.id();
            if score.notes.insert(nid, n).is_some() {
                return Err(ScoreError::DuplicateId(format!(
                    "score note {} duplicated",
                    nid.as_u64()
                )));
            }
        }
        for d in directions {
            if !score.measures.contains_key(&d.measure_id) {
                return Err(ScoreError::MeasureNotFound(d.measure_id));
            }
            let did = d.id();
            if score.directions.insert(did, d).is_some() {
                return Err(ScoreError::DuplicateId(format!(
                    "direction {} duplicated",
                    did.as_u64()
                )));
            }
        }
        for a in attributes {
            if !score.measures.contains_key(&a.measure_id) {
                return Err(ScoreError::MeasureNotFound(a.measure_id));
            }
            let aid = a.id();
            if score.attributes.insert(aid, a).is_some() {
                return Err(ScoreError::DuplicateId(format!(
                    "staff attributes {} duplicated",
                    aid.as_u64()
                )));
            }
        }
        score.reset_allocators_above_max();
        Ok(score)
    }

    fn reset_allocators_above_max(&mut self) {
        fn bump(next: &Cell<u64>, m: u64) {
            next.set(m.saturating_add(1).max(1));
        }
        bump(
            &self.next_part,
            self.parts.keys().map(|k| k.as_u64()).max().unwrap_or(0),
        );
        bump(
            &self.next_measure,
            self.measures.keys().map(|k| k.as_u64()).max().unwrap_or(0),
        );
        bump(
            &self.next_note,
            self.notes.keys().map(|k| k.as_u64()).max().unwrap_or(0),
        );
        bump(
            &self.next_direction,
            self.directions
                .keys()
                .map(|k| k.as_u64())
                .max()
                .unwrap_or(0),
        );
        bump(
            &self.next_attributes,
            self.attributes
                .keys()
                .map(|k| k.as_u64())
                .max()
                .unwrap_or(0),
        );
    }

    pub fn title(&self) -> &str {
        &self.title
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn tempo_map(&self) -> &TempoMap {
        &self.tempo_map
    }
    pub fn divisions(&self) -> u32 {
        self.divisions
    }

    /// テンポマップを直接差し替える（取込・同期専用。通常編集はメトロノーム指示経由）。
    pub fn set_tempo_map(&mut self, map: TempoMap) {
        self.tempo_map = map;
    }
    /// divisions 基準値を差し替える（取込専用）。
    pub fn set_divisions(&mut self, divisions: u32) {
        if divisions > 0 {
            self.divisions = divisions;
        }
    }

    fn alloc(counter: &Cell<u64>) -> u64 {
        let id = counter.get();
        counter.set(counter.get().saturating_add(1));
        id
    }
    pub fn alloc_part_id(&self) -> PartId {
        PartId(Self::alloc(&self.next_part))
    }
    pub fn alloc_measure_id(&self) -> MeasureId {
        MeasureId(Self::alloc(&self.next_measure))
    }
    pub fn alloc_note_id(&self) -> ScoreNoteId {
        ScoreNoteId(Self::alloc(&self.next_note))
    }
    pub fn alloc_direction_id(&self) -> DirectionId {
        DirectionId(Self::alloc(&self.next_direction))
    }
    pub fn alloc_attributes_id(&self) -> StaffAttributesId {
        StaffAttributesId(Self::alloc(&self.next_attributes))
    }

    pub fn part(&self, id: PartId) -> Option<&Part> {
        self.parts.get(&id)
    }
    pub fn measure(&self, id: MeasureId) -> Option<&Measure> {
        self.measures.get(&id)
    }
    pub fn note(&self, id: ScoreNoteId) -> Option<&ScoreNote> {
        self.notes.get(&id)
    }
    pub fn direction(&self, id: DirectionId) -> Option<&Direction> {
        self.directions.get(&id)
    }
    pub fn attributes(&self, id: StaffAttributesId) -> Option<&StaffAttributes> {
        self.attributes.get(&id)
    }

    /// パートの順序（表示順・part-list 順）。内部順序は
    /// 追加・削除・並べ替えのたびに `parts` のキー集合と一致するよう保たれる。
    pub fn part_order(&self) -> &[PartId] {
        &self.part_order
    }

    /// 全パート（表示順）。
    pub fn parts(&self) -> impl Iterator<Item = &Part> {
        self.part_order.iter().filter_map(|id| self.parts.get(id))
    }
    /// `<part-group>` 定義（part-list 出現順）。
    pub fn part_groups(&self) -> &[PartGroup] {
        &self.part_groups
    }
    /// 全小節（ID 順）。
    pub fn measures(&self) -> impl Iterator<Item = &Measure> {
        self.measures.values()
    }
    /// 全音符／休符（ID 順）。
    pub fn notes(&self) -> impl Iterator<Item = &ScoreNote> {
        self.notes.values()
    }
    /// 全指示（ID 順）。
    pub fn directions(&self) -> impl Iterator<Item = &Direction> {
        self.directions.values()
    }
    /// 全スタッフ属性（ID 順）。
    pub fn all_attributes(&self) -> impl Iterator<Item = &StaffAttributes> {
        self.attributes.values()
    }

    pub fn part_count(&self) -> usize {
        self.parts.len()
    }
    pub fn measure_count(&self) -> usize {
        self.measures.len()
    }
    pub fn note_count(&self) -> usize {
        self.notes.len()
    }

    /// パートの小節を index 順に返す。
    pub fn measures_of_part(&self, part_id: PartId) -> Vec<&Measure> {
        let mut v: Vec<&Measure> = self
            .measures
            .values()
            .filter(|m| m.part_id == part_id)
            .collect();
        v.sort_by_key(|m| (m.index, m.id.as_u64()));
        v
    }
    /// 小節内の音符／休符を (staff, voice, offset, chordでない順) で返す。
    pub fn notes_in_measure(&self, measure_id: MeasureId) -> Vec<&ScoreNote> {
        let mut v: Vec<&ScoreNote> = self
            .notes
            .values()
            .filter(|n| n.measure_id == measure_id)
            .collect();
        v.sort_by_key(|n| {
            (
                n.staff,
                n.voice,
                n.offset_ticks,
                n.is_chord_tone,
                n.id.as_u64(),
            )
        });
        v
    }
    /// 小節内の指示を (offset, staff, id) 順に返す。
    pub fn directions_in_measure(&self, measure_id: MeasureId) -> Vec<&Direction> {
        let mut v: Vec<&Direction> = self
            .directions
            .values()
            .filter(|d| d.measure_id == measure_id)
            .collect();
        v.sort_by(|a, b| {
            a.offset_ticks
                .cmp(&b.offset_ticks)
                .then(a.staff.cmp(&b.staff))
                .then(a.id.as_u64().cmp(&b.id.as_u64()))
        });
        v
    }
    /// 小節内のスタッフ属性を staff 順に返す。
    pub fn attributes_in_measure(&self, measure_id: MeasureId) -> Vec<&StaffAttributes> {
        let mut v: Vec<&StaffAttributes> = self
            .attributes
            .values()
            .filter(|a| a.measure_id == measure_id)
            .collect();
        v.sort_by_key(|a| (a.staff, a.id.as_u64()));
        v
    }

    /// 小節 index 一覧（全パートの和集合、昇順）。
    pub fn measure_indices(&self) -> Vec<u32> {
        let mut idx: Vec<u32> = self.measures.values().map(|m| m.index).collect();
        idx.sort_unstable();
        idx.dedup();
        idx
    }

    /// その index の小節の音価（ティック）。全パート・全声部の最大終端。
    /// 音符がなければ、その時点で有効な拍子から求める（無ければ 0）。
    pub fn measure_duration_ticks(&self, index: u32) -> i64 {
        let mut max_end: i64 = 0;
        for m in self.measures.values().filter(|m| m.index == index) {
            for n in self.notes.values().filter(|n| n.measure_id == m.id) {
                max_end = max_end.max(n.end_offset_ticks());
            }
        }
        if max_end > 0 {
            return max_end;
        }
        self.time_signature_at_index(index)
            .map(|ts| ts.ticks_per_bar())
            .unwrap_or(0)
    }

    /// index より前で最後に宣言された拍子（全パート横断で最新位置のもの）。
    pub fn time_signature_at_index(&self, index: u32) -> Option<TimeSignature> {
        // ( measure_index, staff, id ) が最大のものを採用する。
        let mut best: Option<(u32, u32, u64, TimeSignature)> = None;
        for a in self.attributes.values() {
            let Some(ts) = a.time else { continue };
            let Some(m) = self.measures.get(&a.measure_id) else {
                continue;
            };
            if m.index > index {
                continue;
            }
            let cand = (m.index, a.staff, a.id.as_u64(), ts);
            if best
                .as_ref()
                .is_none_or(|b| (cand.0, cand.1, cand.2) >= (b.0, b.1, b.2))
            {
                best = Some(cand);
            }
        }
        best.map(|b| b.3)
    }
    /// index より前で最後に宣言された調号。指定スタッフに無ければ他スタッフの
    /// 調号へフォールバックする（番号なし調号は全段適用の MusicXML 既定に従う）。
    pub fn key_signature_at_index(&self, index: u32, staff: u32) -> Option<KeySignature> {
        let search = |want: Option<u32>| -> Option<KeySignature> {
            let mut best: Option<(u32, u64, KeySignature)> = None;
            for a in self.attributes.values() {
                if want.is_some_and(|w| a.staff != w) {
                    continue;
                }
                let Some(k) = &a.key else { continue };
                let Some(m) = self.measures.get(&a.measure_id) else {
                    continue;
                };
                if m.index > index {
                    continue;
                }
                let cand = (m.index, a.id.as_u64(), k.clone());
                if best.as_ref().is_none_or(|b| (cand.0, cand.1) >= (b.0, b.1)) {
                    best = Some(cand);
                }
            }
            best.map(|b| b.2)
        };
        search(Some(staff)).or_else(|| search(None))
    }

    /// 小節 index ごとの開始ティック（累積和）。index 順の Vec。
    pub fn measure_start_ticks(&self) -> Vec<(u32, i64)> {
        let mut out = Vec::new();
        let mut acc: i64 = 0;
        for idx in self.measure_indices() {
            out.push((idx, acc));
            acc = acc.saturating_add(self.measure_duration_ticks(idx));
        }
        out
    }

    /// メトロノーム指示からテンポマップを再構築する。指示が無ければ現在のマップを維持する。
    pub(crate) fn rebuild_tempo_map(&mut self) {
        let starts: std::collections::BTreeMap<u32, i64> =
            self.measure_start_ticks().into_iter().collect();
        let mut events: Vec<kss_core::TempoEvent> = Vec::new();
        // ID 順に走査し、同一ティックは先勝ち（パート重複の抑止）。
        for d in self.directions.values() {
            let Some(bpm) = d.kind().tempo_micro_bpm() else {
                continue;
            };
            let Some(m) = self.measures.get(&d.measure_id) else {
                continue;
            };
            let Some(start) = starts.get(&m.index) else {
                continue;
            };
            let tick = start.saturating_add(d.offset_ticks);
            if tick < 0 {
                continue;
            }
            if events.iter().any(|e| e.tick.get() == tick) {
                continue;
            }
            events.push(kss_core::TempoEvent {
                tick: kss_core::TickPos(tick),
                bpm,
            });
        }
        if events.is_empty() {
            return;
        }
        if let Ok(map) = TempoMap::from_events(self.tempo_map.sample_rate(), events) {
            self.tempo_map = map;
        }
    }

    // ---- コマンド基盤用（クレート内のみ） ----

    pub(crate) fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }
    /// プロジェクト復元専用: リビジョンをそのまま設定する。
    pub(crate) fn set_revision_raw(&mut self, revision: u64) {
        self.revision = revision;
    }
    pub(crate) fn set_title_raw(&mut self, t: String) {
        self.title = t;
    }
    pub(crate) fn insert_part(&mut self, p: Part) {
        let id = p.id;
        let is_new = !self.parts.contains_key(&id);
        self.parts.insert(id, p);
        if is_new && !self.part_order.contains(&id) {
            self.part_order.push(id);
        }
    }
    pub(crate) fn remove_part_raw(&mut self, id: PartId) {
        self.parts.remove(&id);
        self.part_order.retain(|p| *p != id);
    }
    pub(crate) fn set_part_order_raw(&mut self, order: Vec<PartId>) {
        self.part_order = order;
    }
    pub(crate) fn insert_measure(&mut self, m: Measure) {
        self.measures.insert(m.id, m);
    }
    pub(crate) fn remove_measure_raw(&mut self, id: MeasureId) {
        self.measures.remove(&id);
    }
    pub(crate) fn insert_note(&mut self, n: ScoreNote) {
        self.notes.insert(n.id, n);
    }
    pub(crate) fn remove_note_raw(&mut self, id: ScoreNoteId) {
        self.notes.remove(&id);
    }
    pub(crate) fn insert_direction(&mut self, d: Direction) {
        self.directions.insert(d.id, d);
    }
    pub(crate) fn remove_direction_raw(&mut self, id: DirectionId) {
        self.directions.remove(&id);
    }
    pub(crate) fn insert_attributes(&mut self, a: StaffAttributes) {
        self.attributes.insert(a.id, a);
    }
    pub(crate) fn remove_attributes_raw(&mut self, id: StaffAttributesId) {
        self.attributes.remove(&id);
    }
    pub(crate) fn measures_map(&self) -> &BTreeMap<MeasureId, Measure> {
        &self.measures
    }
    pub(crate) fn notes_map(&self) -> &BTreeMap<ScoreNoteId, ScoreNote> {
        &self.notes
    }
    pub(crate) fn directions_map(&self) -> &BTreeMap<DirectionId, Direction> {
        &self.directions
    }
    pub(crate) fn attributes_map(&self) -> &BTreeMap<StaffAttributesId, StaffAttributes> {
        &self.attributes
    }
    pub(crate) fn set_tempo_map_raw(&mut self, map: TempoMap) {
        self.tempo_map = map;
    }
}
