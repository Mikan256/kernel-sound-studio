//! キーボード音符入力のキー割り当て（GPUI 非依存の純粋関数）。
//!
//! GPUI 層は `Keystroke { key, modifiers }` をここへ渡すだけで、
//! 実際の解釈（どの文字で音名を入れるか等）は単体テストできる。
//! Ctrl/Cmd 修飾のあるキーは GPUI アクション側（コピー等）が処理するため対象外とし、
//! 歌詞 IME 中は呼び出し側／状態側で一切処理しない（衝突回避）。

use kss_score_model::{Accidental, NoteType, Step};

/// キーボード修飾キー。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KeyModifiers {
    pub shift: bool,
    pub alt: bool,
    pub control: bool,
    pub platform: bool,
}

/// キー操作の意味。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScoreKeyAction {
    /// 音符入力モードを開始する（`n`）。
    EnterNoteInput,
    /// 音符入力モードを終了する（Escape）。
    ExitNoteInput,
    /// 指定音名で音符を入力する（現在のオクターブ・音価・付点でカーソルへ）。
    InsertStep {
        step: Step,
        /// Shift=シャープ、Alt=フラット、その他は無指定（画面の入力臨時記号を使う）。
        accidental: Option<Option<Accidental>>,
    },
    /// 現在の音価で休符を入力する。
    InsertRest,
    /// 入力音価を設定する（付点は保持）。
    SetDuration(NoteType),
    /// 入力付点を切り替える（0↔1）。
    ToggleDot,
    /// 入力オクターブを ±1 する。
    ShiftOctave(i32),
    /// 選択音符のタイを切り替える。
    ToggleTie,
    /// 選択範囲のスラー開始／終了を切り替える。
    ToggleSlur,
    /// 選択音符群の音高を段階単位で上下する。
    PitchStep(i32),
    /// 選択音符群を半音単位で上下する（Alt+↑/↓）。
    PitchSemitone(i32),
    /// 前／後の音符を選択する。
    SelectStep(i32),
}

/// キー文字列と修飾キーからアクションを求める。対象外のキーは None。
///
/// - `a`〜`g`: 音符入力（Shift で ♯、Alt で ♭ をその入力に付ける）
/// - `r`: 休符入力、`1`〜`6`: 音価（全・2分・4分・8分・16分・32分）
/// - `.`: 付点切替、`,` / Shift+`.` : 入力オクターブ下げ／上げ
/// - `t`: タイ切替、`s`: スラー切替、`n`: 音符入力モード開始、Escape: 終了
/// - `←/→`: 前後の音符を選択、Alt+↑/↓: 半音移調、↑/↓: 段階の音高移動
/// - Ctrl/Cmd 修飾: None（GPUI アクション側のコピー／ペースト／削除等に委譲）
pub fn map_score_key(key: &str, mods: KeyModifiers) -> Option<ScoreKeyAction> {
    if mods.control || mods.platform {
        return None;
    }
    let k = key.trim();
    // GPUI のキー名は小文字の文字が基本。念のため小文字化して比較する。
    let lower = k.to_ascii_lowercase();
    let step = match lower.as_str() {
        "a" => Some(Step::A),
        "b" => Some(Step::B),
        "c" => Some(Step::C),
        "d" => Some(Step::D),
        "e" => Some(Step::E),
        "f" => Some(Step::F),
        "g" => Some(Step::G),
        _ => None,
    };
    if let Some(step) = step {
        // `n` は音名ではないためここには来ない。
        let accidental = if mods.alt {
            Some(Some(Accidental::Flat))
        } else if mods.shift {
            Some(Some(Accidental::Sharp))
        } else {
            None
        };
        return Some(ScoreKeyAction::InsertStep { step, accidental });
    }
    Some(match lower.as_str() {
        "n" => ScoreKeyAction::EnterNoteInput,
        "escape" | "esc" => ScoreKeyAction::ExitNoteInput,
        "r" => ScoreKeyAction::InsertRest,
        "1" => ScoreKeyAction::SetDuration(NoteType::Whole),
        "2" => ScoreKeyAction::SetDuration(NoteType::Half),
        "3" => ScoreKeyAction::SetDuration(NoteType::Quarter),
        "4" => ScoreKeyAction::SetDuration(NoteType::Eighth),
        "5" => ScoreKeyAction::SetDuration(NoteType::Sixteenth),
        "6" => ScoreKeyAction::SetDuration(NoteType::ThirtySecond),
        "." => {
            if mods.shift {
                ScoreKeyAction::ShiftOctave(1)
            } else {
                ScoreKeyAction::ToggleDot
            }
        }
        "," => ScoreKeyAction::ShiftOctave(-1),
        "t" => ScoreKeyAction::ToggleTie,
        "s" => ScoreKeyAction::ToggleSlur,
        "left" => {
            if mods.alt {
                // Alt+←/→ は既存の横 nudge アクション（GPUI 側）に委譲する。
                return None;
            }
            ScoreKeyAction::SelectStep(-1)
        }
        "right" => {
            if mods.alt {
                return None;
            }
            ScoreKeyAction::SelectStep(1)
        }
        "up" => {
            if mods.alt {
                ScoreKeyAction::PitchSemitone(1)
            } else {
                ScoreKeyAction::PitchStep(1)
            }
        }
        "down" => {
            if mods.alt {
                ScoreKeyAction::PitchSemitone(-1)
            } else {
                ScoreKeyAction::PitchStep(-1)
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain() -> KeyModifiers {
        KeyModifiers::default()
    }

    #[test]
    fn letters_map_to_steps_with_accidentals() {
        assert_eq!(
            map_score_key("c", plain()),
            Some(ScoreKeyAction::InsertStep {
                step: Step::C,
                accidental: None
            })
        );
        assert_eq!(
            map_score_key(
                "f",
                KeyModifiers {
                    shift: true,
                    ..plain()
                }
            ),
            Some(ScoreKeyAction::InsertStep {
                step: Step::F,
                accidental: Some(Some(Accidental::Sharp))
            })
        );
        assert_eq!(
            map_score_key(
                "b",
                KeyModifiers {
                    alt: true,
                    ..plain()
                }
            ),
            Some(ScoreKeyAction::InsertStep {
                step: Step::B,
                accidental: Some(Some(Accidental::Flat))
            })
        );
        // `n` と `r`、`t`、`s` は音名ではない。
        assert_eq!(
            map_score_key("n", plain()),
            Some(ScoreKeyAction::EnterNoteInput)
        );
        assert_eq!(
            map_score_key("r", plain()),
            Some(ScoreKeyAction::InsertRest)
        );
    }

    #[test]
    fn durations_dots_and_octave() {
        assert_eq!(
            map_score_key("3", plain()),
            Some(ScoreKeyAction::SetDuration(NoteType::Quarter))
        );
        assert_eq!(map_score_key(".", plain()), Some(ScoreKeyAction::ToggleDot));
        assert_eq!(
            map_score_key(
                ".",
                KeyModifiers {
                    shift: true,
                    ..plain()
                }
            ),
            Some(ScoreKeyAction::ShiftOctave(1))
        );
        assert_eq!(
            map_score_key(",", plain()),
            Some(ScoreKeyAction::ShiftOctave(-1))
        );
    }

    #[test]
    fn ctrl_and_cmd_are_delegated_and_alt_arrows_horizontal_delegated() {
        assert_eq!(
            map_score_key(
                "c",
                KeyModifiers {
                    control: true,
                    ..plain()
                }
            ),
            None
        );
        assert_eq!(
            map_score_key(
                "v",
                KeyModifiers {
                    platform: true,
                    ..plain()
                }
            ),
            None
        );
        assert_eq!(
            map_score_key(
                "left",
                KeyModifiers {
                    alt: true,
                    ..plain()
                }
            ),
            None
        );
        assert_eq!(
            map_score_key("up", plain()),
            Some(ScoreKeyAction::PitchStep(1))
        );
        assert_eq!(
            map_score_key(
                "up",
                KeyModifiers {
                    alt: true,
                    ..plain()
                }
            ),
            Some(ScoreKeyAction::PitchSemitone(1))
        );
        assert_eq!(
            map_score_key("escape", plain()),
            Some(ScoreKeyAction::ExitNoteInput)
        );
        assert_eq!(map_score_key("z", plain()), None);
    }
}
