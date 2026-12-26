//! 譜面コンテナ（kss-container-score）。
//!
//! - [`state`]: GPUI 非依存のヘッドレス状態。譜面作成、音符入力・選択・編集、
//!   歌詞 IME、再生カーソル同期、MusicXML 入出力、Undo/Redo、レイアウト。
//! - [`canvas`]: GPUI ネイティブ Canvas 描画。ヘッドレスレイアウト結果を
//!   Bravura (SMuFL) グリフと図形で描くだけ。
//! - [`ScoreEditorContainer`]: `kss-container-api` のコンテナ契約実装。
//!   初期化時にのみ Bravura / score-layout 資産をロードする（遅延初期化）。

pub mod canvas;
pub mod font;
pub mod key_input;
pub mod lyric_input;
pub mod state;
pub mod viewport;

pub use canvas::{ScoreCanvasData, paint_score_canvas};
pub use font::{
    BRAVURA_FONT_BYTES, BRAVURA_FONT_SHA256, BRAVURA_OFL_SHA256, BRAVURA_OFL_TEXT,
    bravura_font_registered, ensure_bravura_font, register_bravura_font,
};
pub use key_input::{KeyModifiers, ScoreKeyAction, map_score_key};
pub use lyric_input::{lyric_input_value, new_lyric_input};
pub use state::{LyricImeState, Result, ScoreEditorContainer, ScoreEditorState};
pub use viewport::{
    CanvasTransform, ScoreView, hit_test_measure, hit_test_note, hit_test_notes_in_rect, snap_tick,
    tick_at_measure_x,
};
