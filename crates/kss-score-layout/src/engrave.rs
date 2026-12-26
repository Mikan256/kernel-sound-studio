//! 記譜整形の基礎規則（音高位置・調号・符幹・ビーム・連符）。
//!
//! MusicXML から取り込んだ要素をそのまま描くのではなく、初期記譜範囲
//! （docs/score-subset.md）の規則に従って配置を正規化する。

use kss_core::TimeSignature;
use kss_score_model::{Accidental, Clef, KeySignature, NoteType, ScoreNote, Stem, Step};

/// C=0..B=6 のダイアトニック・インデックス。
pub fn step_index(step: Step) -> i32 {
    match step {
        Step::C => 0,
        Step::D => 1,
        Step::E => 2,
        Step::F => 3,
        Step::G => 4,
        Step::A => 5,
        Step::B => 6,
    }
}

/// オクターブ込みのダイアトニック番号（C4 = 4*7+0 = 28）。
pub fn diatonic_number(step: Step, octave: i32) -> i32 {
    octave * 7 + step_index(step)
}

/// クレフの基準線（下から line 番目）の音をダイアトニック番号で返す。
/// 例: G クレフ line2 = G4、F クレフ line4 = F3。
pub fn clef_reference_diatonic(clef: &Clef) -> i32 {
    let line = clef.line.unwrap_or(match clef.sign.as_str() {
        "F" => 4,
        "C" => 3,
        _ => 2,
    });
    let step = match clef.sign.as_str() {
        "F" => Step::F,
        "C" => Step::C,
        _ => Step::G,
    };
    // G4 = 4*7+4 = 32、G クレフ line2 は下から2番目。オクターブは sign と line から求める。
    let octave = match (clef.sign.as_str(), line) {
        ("F", 4) => 3,
        ("F", 3) => 2,
        ("C", 3) => 4,
        ("C", 4) => 3,
        ("G", 2) => 4,
        ("G", 1) => 3,
        _ => 4,
    };
    diatonic_number(step, octave)
}

/// クレフの最上線（上から1段目）のダイアトニック番号。
pub fn top_line_diatonic(clef: &Clef) -> i32 {
    let line = clef.line.unwrap_or(match clef.sign.as_str() {
        "F" => 4,
        "C" => 3,
        _ => 2,
    });
    let ref_from_top = 5 - line; // 5本線のうち上から何本目か（0 始まり）
    clef_reference_diatonic(clef) + ref_from_top * 2
}

/// 音高の譜面上の y（staff space 単位、最上線を 0、下向き正）。
/// `step`/`octave` は音名そのまま（臨時記号は高さを変えない）。
pub fn staff_y_spaces(clef: &Clef, step: Step, octave: i32) -> f64 {
    let top = top_line_diatonic(clef);
    let d = diatonic_number(step, octave);
    (top - d) as f64 * 0.5
}

/// 調号の fifths から各音名の期待変化量（半音）を返す。C..B の順。
pub fn key_alters(fifths: i32) -> [i32; 7] {
    let mut alters = [0i32; 7];
    if fifths >= 0 {
        // シャープ順: F C G D A E B
        const SHARP_ORDER: [usize; 7] = [3, 0, 4, 1, 5, 2, 6];
        for &idx in SHARP_ORDER.iter().take(fifths.min(7) as usize) {
            alters[idx] = 1;
        }
    } else {
        // フラット順: B E A D G C F
        const FLAT_ORDER: [usize; 7] = [6, 2, 5, 1, 4, 0, 3];
        for &idx in FLAT_ORDER.iter().take((-fifths).min(7) as usize) {
            alters[idx] = -1;
        }
    }
    alters
}

/// 調号の表示順（符頭の左に並べる音名）。fifths が正ならシャープ、負ならフラット。
pub fn key_signature_steps(key: &KeySignature) -> Vec<(Step, Accidental)> {
    if key.fifths >= 0 {
        const SHARP_ORDER: [(Step, Accidental); 7] = [
            (Step::F, Accidental::Sharp),
            (Step::C, Accidental::Sharp),
            (Step::G, Accidental::Sharp),
            (Step::D, Accidental::Sharp),
            (Step::A, Accidental::Sharp),
            (Step::E, Accidental::Sharp),
            (Step::B, Accidental::Sharp),
        ];
        SHARP_ORDER
            .iter()
            .take(key.fifths.min(7) as usize)
            .copied()
            .collect()
    } else {
        const FLAT_ORDER: [(Step, Accidental); 7] = [
            (Step::B, Accidental::Flat),
            (Step::E, Accidental::Flat),
            (Step::A, Accidental::Flat),
            (Step::D, Accidental::Flat),
            (Step::G, Accidental::Flat),
            (Step::C, Accidental::Flat),
            (Step::F, Accidental::Flat),
        ];
        FLAT_ORDER
            .iter()
            .take((-key.fifths).min(7) as usize)
            .copied()
            .collect()
    }
}

/// 音符に表示すべき臨時記号を決める。明示指定があればそれを優先し、
/// 無ければ調号と実際の変化量（セント→半音）の差から導く。
pub fn effective_accidental(
    key_fifths: i32,
    step: Step,
    alter_centi: i32,
    explicit: Option<Accidental>,
) -> Option<Accidental> {
    if let Some(acc) = explicit {
        return Some(acc);
    }
    let expected = key_alters(key_fifths)[step_index(step) as usize];
    let semi = (alter_centi as f64 / 100.0).round() as i32;
    if semi == expected {
        return None;
    }
    if alter_centi % 100 != 0 {
        return Some(Accidental::QuarterSharp);
    }
    Some(match semi {
        0 => Accidental::Natural,
        1 => Accidental::Sharp,
        -1 => Accidental::Flat,
        2 => Accidental::DoubleSharp,
        -2 => Accidental::FlatFlat,
        _ => Accidental::Other,
    })
}

/// 臨時記号のグリフコード。
pub fn accidental_glyph(acc: Accidental) -> char {
    use crate::smuel::cp;
    match acc {
        Accidental::Sharp | Accidental::SharpUp => cp::ACCIDENTAL_SHARP,
        Accidental::Flat | Accidental::FlatUp => cp::ACCIDENTAL_FLAT,
        Accidental::Natural | Accidental::NaturalUp => cp::ACCIDENTAL_NATURAL,
        Accidental::DoubleSharp | Accidental::SharpSharp | Accidental::TripleSharp => {
            cp::ACCIDENTAL_DOUBLE_SHARP
        }
        Accidental::FlatFlat | Accidental::TripleFlat => cp::ACCIDENTAL_DOUBLE_FLAT,
        _ => cp::ACCIDENTAL_NATURAL,
    }
}

/// ビーム何段目まで必要か（8分=1、16分=2...）。ビーム対象外は 0。
pub fn beam_level(note_type: Option<NoteType>) -> u32 {
    match note_type {
        Some(NoteType::Eighth) => 1,
        Some(NoteType::Sixteenth) => 2,
        Some(NoteType::ThirtySecond) => 3,
        Some(NoteType::SixtyFourth) => 4,
        Some(NoteType::OneTwentyEighth) => 5,
        Some(NoteType::TwoFiftySixth) => 6,
        _ => 0,
    }
}

pub fn is_beamable(note: &ScoreNote) -> bool {
    !note.is_rest() && beam_level(note.note_type()) > 0
}

/// 符幹の方向を決める。明示指定（Up/Down）があれば従い、None は無効、
/// 未指定は平均的な譜面位置が中間線より下なら上向き、上なら下向き。
pub fn auto_stem_direction(
    note: &ScoreNote,
    clef: &Clef,
    chord_notes: &[&ScoreNote],
) -> Option<Stem> {
    if let Some(stem) = note.stem() {
        return match stem {
            Stem::None => None,
            other => Some(other),
        };
    }
    let mut sum = 0.0;
    let mut count = 0usize;
    for n in chord_notes {
        if let kss_score_model::ScoreElementKind::Note { step, octave, .. } = n.kind() {
            sum += staff_y_spaces(clef, step, octave);
            count += 1;
        }
    }
    if count == 0 {
        return Some(Stem::Up);
    }
    let avg = sum / count as f64;
    if avg < 2.0 {
        Some(Stem::Down)
    } else if avg > 2.0 {
        Some(Stem::Up)
    } else {
        Some(Stem::Down)
    }
}

/// 自動ビームの 1 グループ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BeamGroup {
    pub staff: u32,
    pub voice: u32,
    pub note_indices: Vec<usize>,
    pub max_level: u32,
}

/// 拍子に沿ってビーム区間を求める。`notes` は同一小節・小節内順。
/// - 明示ビーム（MusicXML の begin/continue/end）があればそれに従う。
/// - 明示が無い連続する 8 分以上の音符（休符を挟まない）は、拍の境界ごとに自動で束ねる。
pub fn plan_auto_beams(notes: &[&ScoreNote], time: TimeSignature) -> Vec<BeamGroup> {
    let beat_ticks = time.ticks_per_beat().max(1);
    let mut groups = Vec::new();
    let mut current: Option<BeamGroup> = None;
    let mut last_key: Option<(u32, u32, i64, i64)> = None;

    let explicit_kind = |n: &ScoreNote| -> Option<kss_score_model::BeamKind> {
        n.beams()
            .iter()
            .find(|b| b.number == 1)
            .or_else(|| n.beams().first())
            .map(|b| b.kind)
    };
    let close = |current: &mut Option<BeamGroup>, groups: &mut Vec<BeamGroup>| {
        if let Some(g) = current.take()
            && g.note_indices.len() >= 2
        {
            groups.push(g);
        }
    };

    for (idx, n) in notes.iter().enumerate() {
        let level = beam_level(n.note_type());
        if n.is_rest() || level == 0 {
            close(&mut current, &mut groups);
            last_key = None;
            continue;
        }
        let explicit = explicit_kind(n);
        let contiguous = match last_key {
            Some((st, v, off, dur)) => {
                st == n.staff() && v == n.voice() && off + dur == n.offset_ticks()
            }
            None => true,
        };
        let same_stream = current
            .as_ref()
            .is_some_and(|g| g.staff == n.staff() && g.voice == n.voice());

        if let Some(kind) = explicit {
            use kss_score_model::BeamKind;
            match kind {
                BeamKind::Begin => {
                    close(&mut current, &mut groups);
                    current = Some(BeamGroup {
                        staff: n.staff(),
                        voice: n.voice(),
                        note_indices: vec![idx],
                        max_level: level,
                    });
                }
                BeamKind::Continue => {
                    if !same_stream {
                        close(&mut current, &mut groups);
                        current = Some(BeamGroup {
                            staff: n.staff(),
                            voice: n.voice(),
                            note_indices: Vec::new(),
                            max_level: level,
                        });
                    }
                    let g = current.as_mut().expect("group opened above");
                    g.note_indices.push(idx);
                    g.max_level = g.max_level.max(level);
                }
                BeamKind::End => {
                    if !same_stream {
                        close(&mut current, &mut groups);
                        current = Some(BeamGroup {
                            staff: n.staff(),
                            voice: n.voice(),
                            note_indices: Vec::new(),
                            max_level: level,
                        });
                    }
                    if let Some(g) = current.as_mut() {
                        g.note_indices.push(idx);
                        g.max_level = g.max_level.max(level);
                    }
                    close(&mut current, &mut groups);
                }
                BeamKind::ForwardHook | BeamKind::BackwardHook => {
                    close(&mut current, &mut groups);
                }
            }
        } else {
            let within_beat = match last_key {
                Some((_, _, off, _)) => off / beat_ticks == n.offset_ticks() / beat_ticks,
                None => true,
            };
            if same_stream
                && contiguous
                && within_beat
                && let Some(g) = current.as_mut()
            {
                g.note_indices.push(idx);
                g.max_level = g.max_level.max(level);
            } else {
                close(&mut current, &mut groups);
                current = Some(BeamGroup {
                    staff: n.staff(),
                    voice: n.voice(),
                    note_indices: vec![idx],
                    max_level: level,
                });
            }
        }
        last_key = Some((n.staff(), n.voice(), n.offset_ticks(), n.duration_ticks()));
    }
    close(&mut current, &mut groups);
    groups
}

/// スタッフ番号→クレフを、その小節までの属性履歴から解決する。
pub struct ClefResolver {
    clefs: std::collections::BTreeMap<u32, Clef>,
}

impl ClefResolver {
    pub fn new(staves: u32) -> Self {
        let mut clefs = std::collections::BTreeMap::new();
        for staff in 1..=staves.max(1) {
            clefs.insert(
                staff,
                if staff == 1 {
                    Clef {
                        sign: "G".into(),
                        line: Some(2),
                        clef_octave_change: 0,
                    }
                } else {
                    Clef {
                        sign: "F".into(),
                        line: Some(4),
                        clef_octave_change: 0,
                    }
                },
            );
        }
        Self { clefs }
    }
    pub fn apply(&mut self, attrs: &kss_score_model::StaffAttributes) {
        if let Some(c) = attrs.clefs().first() {
            self.clefs.insert(attrs.staff(), c.clone());
        }
    }
    pub fn get(&self, staff: u32) -> &Clef {
        self.clefs
            .get(&staff)
            .unwrap_or_else(|| self.clefs.values().next().expect("at least one clef"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clef_and_pitch_positions() {
        let treble = Clef {
            sign: "G".into(),
            line: Some(2),
            clef_octave_change: 0,
        };
        let bass = Clef {
            sign: "F".into(),
            line: Some(4),
            clef_octave_change: 0,
        };
        assert_eq!(top_line_diatonic(&treble), diatonic_number(Step::F, 5));
        assert_eq!(top_line_diatonic(&bass), diatonic_number(Step::A, 3));
        assert_eq!(staff_y_spaces(&treble, Step::F, 5), 0.0);
        assert_eq!(staff_y_spaces(&treble, Step::E, 4), 4.0);
        assert_eq!(staff_y_spaces(&treble, Step::C, 4), 5.0);
        assert_eq!(staff_y_spaces(&bass, Step::A, 3), 0.0);
        assert_eq!(staff_y_spaces(&bass, Step::C, 4), -1.0);
    }

    #[test]
    fn key_signatures_and_accidentals() {
        assert_eq!(key_alters(0), [0; 7]);
        assert_eq!(key_alters(1)[3], 1); // F#
        assert_eq!(key_alters(-2)[6], -1); // Bb
        assert_eq!(key_alters(-2)[2], -1); // Eb
        assert_eq!(
            effective_accidental(0, Step::C, 100, None),
            Some(Accidental::Sharp)
        );
        assert_eq!(effective_accidental(1, Step::F, 100, None), None);
        assert_eq!(
            effective_accidental(1, Step::F, 0, None),
            Some(Accidental::Natural)
        );
        assert_eq!(
            key_signature_steps(&KeySignature {
                fifths: -2,
                mode: None
            }),
            vec![(Step::B, Accidental::Flat), (Step::E, Accidental::Flat)]
        );
    }

    #[test]
    fn beam_levels_and_clef_resolver() {
        assert_eq!(beam_level(Some(NoteType::Quarter)), 0);
        assert_eq!(beam_level(Some(NoteType::Eighth)), 1);
        assert_eq!(beam_level(Some(NoteType::Sixteenth)), 2);
        let r = ClefResolver::new(2);
        assert_eq!(r.get(1).sign, "G");
        assert_eq!(r.get(2).sign, "F");
    }
}
