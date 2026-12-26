//! 画面鍵盤のヘッドレス状態と矩形レイアウト（GPUI 非依存）。
//!
//! 押下状態はこのモジュールが持ち、発音は `ShellState` が
//! リアルタイム出力のライブ試聴ハンドルへ転送する。

/// 画面鍵盤の1鍵の情報。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyboardKey {
    /// MIDI ノート番号。
    pub note: u8,
    /// 黒鍵か。
    pub black: bool,
}

/// 画面鍵盤の1鍵の矩形（左から順に並ぶ白鍵基準の写像）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyRect {
    /// MIDI ノート番号。
    pub note: u8,
    /// 黒鍵か。
    pub black: bool,
    /// 左端（幅に対する比率でなく絶対値。呼び出し側が単位を決める）。
    pub x: f64,
    /// 上端。
    pub y: f64,
    /// 幅。
    pub width: f64,
    /// 高さ。
    pub height: f64,
}

/// 画面鍵盤の押下状態。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenKeyboard {
    base_note: u8,
    key_count: usize,
    pressed: Vec<u8>,
}

impl Default for ScreenKeyboard {
    fn default() -> Self {
        Self::new()
    }
}

impl ScreenKeyboard {
    /// 既定範囲: MIDI 48（C3）から25鍵（48..=72）。
    pub fn new() -> Self {
        Self::with_range(48, 25)
    }

    /// 範囲を指定して作る（範囲外は 0..=127 へ制限）。
    pub fn with_range(base_note: u8, key_count: usize) -> Self {
        let base_note = base_note.min(127);
        let max_count = 128 - base_note as usize;
        Self {
            base_note,
            key_count: key_count.clamp(1, max_count),
            pressed: Vec::new(),
        }
    }

    /// 最下位ノート。
    pub fn base_note(&self) -> u8 {
        self.base_note
    }

    /// 鍵数。
    pub fn key_count(&self) -> usize {
        self.key_count
    }

    /// 表示する全鍵（低音から高音の順）。
    pub fn keys(&self) -> Vec<KeyboardKey> {
        (0..self.key_count)
            .map(|i| {
                let note = self.base_note + i as u8;
                KeyboardKey {
                    note,
                    black: is_black_key(note),
                }
            })
            .collect()
    }

    /// 範囲に含まれるノートか。
    pub fn contains(&self, note: u8) -> bool {
        note >= self.base_note && ((note - self.base_note) as usize) < self.key_count
    }

    /// 鍵を押す。範囲外なら `false`。再押下も保持したまま `true` を返す。
    pub fn press(&mut self, note: u8) -> bool {
        if !self.contains(note) {
            return false;
        }
        if !self.pressed.contains(&note) {
            self.pressed.push(note);
            self.pressed.sort_unstable();
        }
        true
    }

    /// 鍵を離す。押されていなければ `false`。
    pub fn release(&mut self, note: u8) -> bool {
        if let Some(pos) = self.pressed.iter().position(|&n| n == note) {
            self.pressed.remove(pos);
            true
        } else {
            false
        }
    }

    /// 全鍵を離し、離したノート一覧を返す。
    pub fn release_all(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.pressed)
    }

    /// 押下中のノート（昇順）。
    pub fn pressed(&self) -> &[u8] {
        &self.pressed
    }

    /// 指定ノートが押下中か。
    pub fn is_pressed(&self, note: u8) -> bool {
        self.pressed.contains(&note)
    }
}

/// 黒鍵判定（C=0 を基準に C#, D#, F#, G#, A#）。
pub fn is_black_key(note: u8) -> bool {
    matches!(note % 12, 1 | 3 | 6 | 8 | 10)
}

/// 矩形レイアウトへ写像する。
///
/// 白鍵を幅いっぱいに並べ、黒鍵は直前の白鍵との境界へ重ねる。
/// 戻り値は低音から高音の順。
pub fn layout_keyboard(keyboard: &ScreenKeyboard, width: f64, height: f64) -> Vec<KeyRect> {
    let keys = keyboard.keys();
    let white_count = keys.iter().filter(|k| !k.black).count().max(1);
    let white_w = width / white_count as f64;
    let black_w = white_w * 0.62;
    let black_h = height * 0.62;
    let mut rects = Vec::with_capacity(keys.len());
    let mut white_index = 0usize;
    for key in &keys {
        if key.black {
            // 直前の白鍵の右端が境界。white_index は直前までの白鍵数。
            let x = white_index as f64 * white_w - black_w / 2.0;
            rects.push(KeyRect {
                note: key.note,
                black: true,
                x,
                y: 0.0,
                width: black_w,
                height: black_h,
            });
        } else {
            rects.push(KeyRect {
                note: key.note,
                black: false,
                x: white_index as f64 * white_w,
                y: 0.0,
                width: white_w,
                height,
            });
            white_index += 1;
        }
    }
    rects
}

/// ノート番号の表示名（例: 60 → "C4"、61 → "C#4"）。
pub fn note_name(note: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let name = NAMES[(note % 12) as usize];
    let octave = (note / 12) as i16 - 1;
    format!("{name}{octave}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn press_release_and_range() {
        let mut kb = ScreenKeyboard::new();
        assert_eq!(kb.base_note(), 48);
        assert_eq!(kb.key_count(), 25);
        assert!(kb.press(60));
        assert!(kb.press(60));
        assert!(kb.press(64));
        assert_eq!(kb.pressed(), &[60, 64]);
        assert!(kb.is_pressed(60));
        assert!(kb.release(60));
        assert!(!kb.release(60));
        assert_eq!(kb.pressed(), &[64]);
        assert!(!kb.press(47));
        assert!(!kb.press(73));
        assert_eq!(kb.release_all(), vec![64]);
        assert!(kb.pressed().is_empty());
    }

    #[test]
    fn layout_covers_width_and_black_keys_overlap() {
        let kb = ScreenKeyboard::new();
        let rects = layout_keyboard(&kb, 1400.0, 120.0);
        assert_eq!(rects.len(), 25);
        let whites: Vec<_> = rects.iter().filter(|r| !r.black).collect();
        assert_eq!(whites.len(), 15);
        assert_eq!(whites[0].x, 0.0);
        assert!((whites.last().unwrap().x + whites.last().unwrap().width - 1400.0).abs() < 1e-9);
        let black = rects.iter().find(|r| r.note == 49).unwrap();
        assert!(black.black);
        // C#3 は C3 と D3 の境界に重なる。
        assert!(black.x < whites[1].x && black.x + black.width > whites[1].x);
        assert!(black.height < 120.0);
        assert_eq!(rects.first().unwrap().note, 48);
        assert_eq!(rects.last().unwrap().note, 72);
    }

    #[test]
    fn note_names() {
        assert_eq!(note_name(60), "C4");
        assert_eq!(note_name(61), "C#4");
        assert_eq!(note_name(69), "A4");
        assert_eq!(note_name(48), "C3");
    }
}
