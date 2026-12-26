//! MusicXML サブセット入出力（kss-score-xml）。
//!
//! MuseScore が書き出す MusicXML 3.1/4.0 系のうち、初期記譜範囲（docs/score-subset.md）の
//! パート／段／小節／声部、音符／休符／和音、付点、基本連符（3連符を含む）、タイ、
//! ビーム、臨時記号、調号／拍子／音部記号、歌詞、基本強弱／アーティキュレーション、
//! 基本スラー、テンポ（メトロノーム記号・sound tempo）、リピート小節線、クレシェンド
//! ヘアピンの入出力を担う。取込結果は `kss-score-model` の自前モデルへ正規化し、
//! 書出は MuseScore で再インポートできる MusicXML を生成する。
//!
//! ## 未対応の MusicXML 要素（取込時に [`ImportReport`] へ記録し、無言で落とさない）
//!
//! - 装飾音（grace）・キュー音符（cue）: スキップする
//! - ハーモニー記号（harmony）、フィギュアバス（figured-bass）、コードダイアグラム
//! - ペダル（pedal）、演奏指示の残り（listen / sound の再生詳細）、midi-instrument 等の再生機器情報
//! - 終了記号（volta / ending）: 警告のみ（再生展開では無視する）
//! - 複合拍子（3+2/8 等）: 先頭の拍子のみ採用する
//! - print / layout / part-group / staff-details / transpose / measure-style 等のレイアウト・編成指定
//! - 歌詞の extend・elision、複数行歌詞の書式詳細（行自体は保持する）
//! - オーナメント、音技（technical）、グリッサンド／スライド、フェルマータ、休止記号等の notations 詳細
//! - 移調楽器の transpose、スコルデータ（scordatura）
//!
//! 上記は [`UNSUPPORTED_ELEMENTS`] にも列挙する。取込で遭遇した場合は
//! [`ImportReport::unsupported_elements`] に要素名が入り、書出には含まれない。
//!

pub mod engine_bridge;
pub mod export;
pub mod import;
pub mod xml;

use std::fmt;

use kss_score_model::ScoreError;

pub use engine_bridge::engine_midi_events;
pub use export::to_musicxml;
pub use import::{ImportReport, import_file, import_str};

/// このクレートで保持しない MusicXML 要素の一覧（ドキュメント上の明示）。
pub const UNSUPPORTED_ELEMENTS: &[&str] = &[
    "grace / cue notes (skipped)",
    "harmony / figured-bass / chord diagrams",
    "pedal notation",
    "ending (volta) playback expansion",
    "composite time signatures (first term is used)",
    "print / layout / part-group / staff-details / transpose / measure-style",
    "listen / sound playback details (midi-instrument etc.)",
    "lyric extend / elision formatting",
    "ornaments / technical / glissando / slide / fermata in notations",
    "scordatura",
];

/// MusicXML 入出力のエラー。
#[derive(Debug)]
pub enum XmlError {
    /// XML 構文エラー。
    Parse(String),
    /// 譜面モデルとの整合エラー。
    InvalidScore(String),
    /// ファイル読み込みエラー。
    Io {
        path: std::path::PathBuf,
        source: std::io::Error,
    },
    /// 譜面モデルのエラー。
    Score(ScoreError),
}

impl fmt::Display for XmlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            XmlError::Parse(m) => write!(f, "xml parse error: {m}"),
            XmlError::InvalidScore(m) => write!(f, "invalid score: {m}"),
            XmlError::Io { path, source } => {
                write!(f, "failed to read {}: {source}", path.display())
            }
            XmlError::Score(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for XmlError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            XmlError::Io { source, .. } => Some(source),
            XmlError::Score(e) => Some(e),
            _ => None,
        }
    }
}

impl From<ScoreError> for XmlError {
    fn from(e: ScoreError) -> Self {
        XmlError::Score(e)
    }
}

/// 戻り値。
pub type Result<T> = std::result::Result<T, XmlError>;

/// `from_musicxml` として取込する（[`import_str`] の別名）。
pub fn from_musicxml(
    xml: &str,
    sample_rate: kss_core::SampleRate,
    default_bpm: kss_core::MicroBpm,
) -> Result<(kss_score_model::Score, ImportReport)> {
    import_str(xml, sample_rate, default_bpm)
}
