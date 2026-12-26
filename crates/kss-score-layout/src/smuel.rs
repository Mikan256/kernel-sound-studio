//! SMuFL / Bravura (OFL) のグリフ計測表。
//!
//! このクレートはヘッドレス（GPUI 非依存）でレイアウトを決めるため、
//! フォントバイナリを実行時に読まず、Bravura 1.392 系の SMuFL グリフに
//! 対応する計測値（staff space 単位）を静的表として持つ。
//!
//! 座標系は「1 staff space = 1.0」、ベースライン原点で、y は下向き正。
//! Bravura は SMuFL 準拠で 1 em = 4 staff spaces（[`STAFF_SPACES_PER_EM`]）。
//! グリフの輪郭データそのものはフォントファイル（OFL 1.1）が持つ。
//! この表は配置決定のためのメトリクスであり、製品動作に外部エングレーバや
//! フォントパーサを組み込まない（ADR-0004）。
//!
//! ライセンス: Bravura は SIL Open Font License 1.1（OFL）。
//! 再配布時は `bravura-font` 資産と共に OFL 本文を同梱する。

use kss_score_model::{Dynamic, NoteType};

/// 1 em あたりの staff space 数（SMuFL 仕様: 1 em = 4 staff spaces）。
pub const STAFF_SPACES_PER_EM: f64 = 4.0;

/// 音楽フォントのファミリー名。
pub const BRAVURA_FONT_NAME: &str = "Bravura";

/// Bravura (OFL 1.1) のライセンス表示（ドキュメント／UI 用）。
pub const BRAVURA_OFL_NOTICE: &str = "Bravura music font, SMuFL compliant. Copyright Steinberg Media Technologies GmbH. SIL Open Font License 1.1.";

/// 計測情報の出所を示す識別子（決定論的スナップショットに含める）。
pub const BRAVURA_METRICS_VERSION: &str = "SMuFL-1.4/Bravura-1.392-table";

/// グリフのコードポイント（SMuFL）。
pub mod cp {
    pub const G_CLEF: char = '\u{E050}';
    pub const F_CLEF: char = '\u{E062}';
    pub const C_CLEF: char = '\u{E05C}';
    pub const TIME_SIG_0: char = '\u{E080}';
    pub const TIME_SIG_1: char = '\u{E081}';
    pub const TIME_SIG_2: char = '\u{E082}';
    pub const TIME_SIG_3: char = '\u{E083}';
    pub const TIME_SIG_4: char = '\u{E084}';
    pub const TIME_SIG_5: char = '\u{E085}';
    pub const TIME_SIG_6: char = '\u{E086}';
    pub const TIME_SIG_7: char = '\u{E087}';
    pub const TIME_SIG_8: char = '\u{E088}';
    pub const TIME_SIG_9: char = '\u{E089}';

    pub const NOTEHEAD_WHOLE: char = '\u{E0A2}';
    pub const NOTEHEAD_HALF: char = '\u{E0A3}';
    pub const NOTEHEAD_BLACK: char = '\u{E0A4}';

    pub const FLAG_8TH_UP: char = '\u{E240}';
    pub const FLAG_8TH_DOWN: char = '\u{E241}';
    pub const FLAG_16TH_UP: char = '\u{E242}';
    pub const FLAG_16TH_DOWN: char = '\u{E243}';

    pub const ACCIDENTAL_FLAT: char = '\u{E260}';
    pub const ACCIDENTAL_NATURAL: char = '\u{E261}';
    pub const ACCIDENTAL_SHARP: char = '\u{E262}';
    pub const ACCIDENTAL_DOUBLE_SHARP: char = '\u{E263}';
    pub const ACCIDENTAL_DOUBLE_FLAT: char = '\u{E264}';

    pub const AUGMENTATION_DOT: char = '\u{E1E7}';

    pub const REST_WHOLE: char = '\u{E4E3}';
    pub const REST_HALF: char = '\u{E4E4}';
    pub const REST_QUARTER: char = '\u{E4E5}';
    pub const REST_8TH: char = '\u{E4E6}';
    pub const REST_16TH: char = '\u{E4E7}';
    pub const REST_32ND: char = '\u{E4E8}';
    pub const REST_64TH: char = '\u{E4E9}';

    pub const ARTIC_STACCATO_ABOVE: char = '\u{E4A2}';
    pub const ARTIC_STACCATO_BELOW: char = '\u{E4A3}';
    pub const ARTIC_ACCENT_ABOVE: char = '\u{E4A0}';
    pub const ARTIC_ACCENT_BELOW: char = '\u{E4A1}';
    pub const ARTIC_TENUTO_ABOVE: char = '\u{E4A4}';
    pub const ARTIC_TENUTO_BELOW: char = '\u{E4A5}';

    pub const DYNAMIC_PIANO: char = '\u{E520}';
    pub const DYNAMIC_MEZZO: char = '\u{E521}';
    pub const DYNAMIC_FORTE: char = '\u{E522}';
    pub const DYNAMIC_RINFORZANDO: char = '\u{E523}';
    pub const DYNAMIC_SFORZANDO: char = '\u{E524}';
    pub const DYNAMIC_PP: char = '\u{E52B}';
    pub const DYNAMIC_MP: char = '\u{E52C}';
    pub const DYNAMIC_MF: char = '\u{E52D}';
    pub const DYNAMIC_FF: char = '\u{E52F}';
    pub const DYNAMIC_PPP: char = '\u{E52A}';
    pub const DYNAMIC_PPPP: char = '\u{E529}';
    pub const DYNAMIC_FFF: char = '\u{E530}';
    pub const DYNAMIC_FFFF: char = '\u{E531}';
    pub const DYNAMIC_SFZ: char = '\u{E535}';
    pub const DYNAMIC_NIENTE: char = '\u{E526}';
}

/// グリフの計測情報。単位は staff space。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlyphMetrics {
    pub code: char,
    pub name: &'static str,
    /// 水平送り幅（staff spaces）。
    pub advance: f64,
    /// インクの外接矩形 `(x_min, y_min, x_max, y_max)`（ベースライン原点・y 下向き）。
    pub bbox: (f64, f64, f64, f64),
    /// 符幹の取り付け点（上向き / 下向き）。`(x, y)`。
    pub stem_up: (f64, f64),
    pub stem_down: (f64, f64),
}

const fn m(
    code: char,
    name: &'static str,
    advance: f64,
    bbox: (f64, f64, f64, f64),
    stem_up: (f64, f64),
    stem_down: (f64, f64),
) -> GlyphMetrics {
    GlyphMetrics {
        code,
        name,
        advance,
        bbox,
        stem_up,
        stem_down,
    }
}

/// Bravura の主要グリフ計測表（staff space 単位）。
pub const BRAVURA_GLYPHS: &[GlyphMetrics] = &[
    m(
        cp::G_CLEF,
        "gClef",
        2.68,
        (-0.93, -2.75, 1.68, 4.03),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::F_CLEF,
        "fClef",
        2.57,
        (-1.15, -0.75, 1.72, 3.95),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::C_CLEF,
        "cClef",
        2.30,
        (-1.05, -1.55, 1.25, 2.55),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::TIME_SIG_0,
        "timeSig0",
        1.14,
        (-0.57, -1.15, 0.57, 2.15),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::TIME_SIG_1,
        "timeSig1",
        1.14,
        (-0.50, -1.08, 0.50, 2.08),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::TIME_SIG_2,
        "timeSig2",
        1.14,
        (-0.55, -1.15, 0.55, 2.15),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::TIME_SIG_3,
        "timeSig3",
        1.14,
        (-0.55, -1.15, 0.55, 2.15),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::TIME_SIG_4,
        "timeSig4",
        1.14,
        (-0.57, -1.15, 0.57, 2.15),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::TIME_SIG_5,
        "timeSig5",
        1.14,
        (-0.55, -1.15, 0.55, 2.15),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::TIME_SIG_6,
        "timeSig6",
        1.14,
        (-0.55, -1.15, 0.55, 2.15),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::TIME_SIG_7,
        "timeSig7",
        1.14,
        (-0.55, -1.15, 0.55, 2.15),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::TIME_SIG_8,
        "timeSig8",
        1.14,
        (-0.55, -1.15, 0.55, 2.15),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::TIME_SIG_9,
        "timeSig9",
        1.14,
        (-0.55, -1.15, 0.55, 2.15),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::NOTEHEAD_WHOLE,
        "noteheadWhole",
        1.56,
        (-0.78, -0.52, 0.78, 0.52),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::NOTEHEAD_HALF,
        "noteheadHalf",
        1.18,
        (-0.59, -0.55, 0.59, 0.55),
        (0.53, 0.16),
        (0.53, 0.16),
    ),
    m(
        cp::NOTEHEAD_BLACK,
        "noteheadBlack",
        1.18,
        (-0.59, -0.54, 0.59, 0.54),
        (0.53, 0.16),
        (0.53, 0.16),
    ),
    m(
        cp::FLAG_8TH_UP,
        "flag8thUp",
        0.74,
        (-0.10, -2.40, 0.90, 0.72),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::FLAG_8TH_DOWN,
        "flag8thDown",
        0.74,
        (-0.90, -0.72, 0.10, 2.40),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::FLAG_16TH_UP,
        "flag16thUp",
        0.94,
        (-0.10, -3.10, 1.15, 0.72),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::FLAG_16TH_DOWN,
        "flag16thDown",
        0.94,
        (-1.15, -0.72, 0.10, 3.10),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::ACCIDENTAL_FLAT,
        "accidentalFlat",
        0.82,
        (-0.42, -1.35, 0.46, 0.65),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::ACCIDENTAL_NATURAL,
        "accidentalNatural",
        0.72,
        (-0.40, -1.25, 0.40, 1.25),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::ACCIDENTAL_SHARP,
        "accidentalSharp",
        0.82,
        (-0.45, -1.25, 0.45, 1.25),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::ACCIDENTAL_DOUBLE_SHARP,
        "accidentalDoubleSharp",
        0.96,
        (-0.48, -0.55, 0.48, 0.55),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::ACCIDENTAL_DOUBLE_FLAT,
        "accidentalDoubleFlat",
        1.34,
        (-0.86, -1.35, 0.86, 0.65),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::AUGMENTATION_DOT,
        "augmentationDot",
        0.48,
        (-0.24, -0.24, 0.24, 0.24),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::REST_WHOLE,
        "restWhole",
        1.24,
        (-0.62, -0.30, 0.62, 0.40),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::REST_HALF,
        "restHalf",
        1.24,
        (-0.62, -0.42, 0.62, 0.12),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::REST_QUARTER,
        "restQuarter",
        1.24,
        (-0.45, -1.05, 0.55, 1.20),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::REST_8TH,
        "rest8th",
        0.98,
        (-0.32, -0.72, 0.52, 0.72),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::REST_16TH,
        "rest16th",
        0.98,
        (-0.32, -0.72, 0.62, 1.12),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::REST_32ND,
        "rest32nd",
        0.98,
        (-0.32, -0.72, 0.68, 1.52),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::REST_64TH,
        "rest64th",
        0.98,
        (-0.32, -0.72, 0.72, 1.92),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::ARTIC_STACCATO_ABOVE,
        "articStaccatoAbove",
        0.40,
        (-0.20, -0.20, 0.20, 0.20),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::ARTIC_STACCATO_BELOW,
        "articStaccatoBelow",
        0.40,
        (-0.20, -0.20, 0.20, 0.20),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::ARTIC_ACCENT_ABOVE,
        "articAccentAbove",
        1.02,
        (-0.51, -0.48, 0.51, 0.36),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::ARTIC_ACCENT_BELOW,
        "articAccentBelow",
        1.02,
        (-0.51, -0.36, 0.51, 0.48),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::ARTIC_TENUTO_ABOVE,
        "articTenutoAbove",
        0.94,
        (-0.47, -0.16, 0.47, 0.04),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::ARTIC_TENUTO_BELOW,
        "articTenutoBelow",
        0.94,
        (-0.47, -0.04, 0.47, 0.16),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::DYNAMIC_PIANO,
        "dynamicPiano",
        1.10,
        (-0.55, -0.85, 0.55, 0.62),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::DYNAMIC_MEZZO,
        "dynamicMezzo",
        1.08,
        (-0.54, -0.85, 0.54, 0.62),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::DYNAMIC_FORTE,
        "dynamicForte",
        1.24,
        (-0.62, -0.92, 0.62, 0.66),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::DYNAMIC_RINFORZANDO,
        "dynamicRinforzando",
        1.34,
        (-0.67, -0.85, 0.67, 0.62),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::DYNAMIC_SFORZANDO,
        "dynamicSforzando",
        1.64,
        (-0.82, -0.92, 0.82, 0.66),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::DYNAMIC_PP,
        "dynamicPP",
        1.72,
        (-0.86, -0.85, 0.86, 0.62),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::DYNAMIC_MP,
        "dynamicMP",
        1.64,
        (-0.82, -0.85, 0.82, 0.62),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::DYNAMIC_MF,
        "dynamicMF",
        1.72,
        (-0.86, -0.92, 0.86, 0.66),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::DYNAMIC_FF,
        "dynamicFF",
        2.18,
        (-1.09, -0.92, 1.09, 0.66),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::DYNAMIC_PPP,
        "dynamicPPP",
        2.30,
        (-1.15, -0.85, 1.15, 0.62),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::DYNAMIC_PPPP,
        "dynamicPPPP",
        2.88,
        (-1.44, -0.85, 1.44, 0.62),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::DYNAMIC_FFF,
        "dynamicFFF",
        2.76,
        (-1.38, -0.92, 1.38, 0.66),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::DYNAMIC_FFFF,
        "dynamicFFFF",
        3.34,
        (-1.67, -0.92, 1.67, 0.66),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
    m(
        cp::DYNAMIC_SFZ,
        "dynamicForzando",
        2.22,
        (-1.11, -1.25, 1.11, 0.78),
        (0.0, 0.0),
        (0.0, 0.0),
    ),
];

/// コードポイントから計測情報を引く。
pub fn glyph_metrics(code: char) -> Option<&'static GlyphMetrics> {
    BRAVURA_GLYPHS.iter().find(|g| g.code == code)
}

/// 拍子数字のグリフ（0〜9）。範囲外は None。
pub fn time_sig_digit_glyph(digit: u32) -> Option<char> {
    if digit > 9 {
        return None;
    }
    Some(char::from_u32(cp::TIME_SIG_0 as u32 + digit).unwrap_or(cp::TIME_SIG_0))
}

/// 音符タイプに対応する符頭グリフ。
pub fn notehead_glyph(note_type: Option<NoteType>) -> char {
    match note_type {
        Some(NoteType::Whole) => cp::NOTEHEAD_WHOLE,
        Some(NoteType::Half) => cp::NOTEHEAD_HALF,
        _ => cp::NOTEHEAD_BLACK,
    }
}

/// 休符タイプに対応する休符グリフ。None（全小節休符）は全休符。
pub fn rest_glyph(note_type: Option<NoteType>) -> char {
    match note_type {
        Some(NoteType::Long | NoteType::Breve | NoteType::Whole) | None => cp::REST_WHOLE,
        Some(NoteType::Half) => cp::REST_HALF,
        Some(NoteType::Quarter) => cp::REST_QUARTER,
        Some(NoteType::Eighth) => cp::REST_8TH,
        Some(NoteType::Sixteenth) => cp::REST_16TH,
        Some(NoteType::ThirtySecond) => cp::REST_32ND,
        _ => cp::REST_64TH,
    }
}

/// 強弱記号に対応する SMuFL グリフ。組み合わせが無いものは None（テキスト表示へ退避）。
pub fn dynamic_glyph(dynamic: &Dynamic) -> Option<char> {
    Some(match dynamic {
        Dynamic::Ppppp | Dynamic::Pppp => cp::DYNAMIC_PPPP,
        Dynamic::Ppp => cp::DYNAMIC_PPP,
        Dynamic::Pp => cp::DYNAMIC_PP,
        Dynamic::P => cp::DYNAMIC_PIANO,
        Dynamic::Mp => cp::DYNAMIC_MP,
        Dynamic::Mf => cp::DYNAMIC_MF,
        Dynamic::F => cp::DYNAMIC_FORTE,
        Dynamic::Ff => cp::DYNAMIC_FF,
        Dynamic::Fff => cp::DYNAMIC_FFF,
        Dynamic::Ffff | Dynamic::Fffff => cp::DYNAMIC_FFFF,
        Dynamic::Sf | Dynamic::Sfz | Dynamic::Sff | Dynamic::Sfpp | Dynamic::Fp => cp::DYNAMIC_SFZ,
        Dynamic::Rf | Dynamic::Rfz => cp::DYNAMIC_RINFORZANDO,
        Dynamic::SfzP => cp::DYNAMIC_SFORZANDO,
        Dynamic::N => cp::DYNAMIC_NIENTE,
        Dynamic::Other(_) => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smufl_table_is_consistent() {
        assert!(BRAVURA_GLYPHS.len() >= 50);
        for g in BRAVURA_GLYPHS {
            assert!(g.advance > 0.0, "{}", g.name);
            assert!(g.bbox.2 > g.bbox.0, "{}", g.name);
            assert!(g.bbox.3 > g.bbox.1, "{}", g.name);
        }
        let mut names: Vec<_> = BRAVURA_GLYPHS.iter().map(|g| g.name).collect();
        names.sort_unstable();
        let n = names.len();
        names.dedup();
        assert_eq!(names.len(), n, "glyph names must be unique");
    }

    #[test]
    fn codepoints_match_smufl_ranges() {
        // SMuFL の主要領域（U+E000..U+E5FF）に収まる。
        for g in BRAVURA_GLYPHS {
            let c = g.code as u32;
            assert!((0xE000..=0xE5FF).contains(&c), "{} = {c:#x}", g.name);
        }
        assert_eq!(time_sig_digit_glyph(4), Some('\u{E084}'));
        assert_eq!(time_sig_digit_glyph(10), None);
        assert_eq!(BRAVURA_FONT_NAME, "Bravura");
        assert!(BRAVURA_OFL_NOTICE.contains("SIL Open Font License"));
        assert_eq!(STAFF_SPACES_PER_EM, 4.0);
    }

    #[test]
    fn dynamic_mapping_covers_core_set() {
        assert_eq!(dynamic_glyph(&Dynamic::P), Some('\u{E520}'));
        assert_eq!(dynamic_glyph(&Dynamic::Pp), Some('\u{E52B}'));
        assert_eq!(dynamic_glyph(&Dynamic::Mf), Some('\u{E52D}'));
        assert_eq!(dynamic_glyph(&Dynamic::Ff), Some('\u{E52F}'));
        assert_eq!(dynamic_glyph(&Dynamic::Sfz), Some('\u{E535}'));
        assert!(dynamic_glyph(&Dynamic::Other("custom".into())).is_none());
    }
}
