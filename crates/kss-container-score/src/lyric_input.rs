//! 歌詞 IME 用の GPUI テキスト入力経路。
//!
//! `gpui-component` の `InputState`（IME 対応の単一行テキスト入力）を
//! 譜面コンテナ側で生成する。ヘッドレス状態の
//! [`ScoreEditorState::set_lyric_composition`] /
//! [`ScoreEditorState::confirm_lyric_composition`] /
//! [`ScoreEditorState::commit_lyric_input`] と接続して使う。
//!
//! [`ScoreEditorState::set_lyric_composition`]: crate::ScoreEditorState::set_lyric_composition

use gpui::{App, AppContext as _, Entity, Window};
use gpui_component::input::InputState;

/// IME 対応の歌詞入力欄（単一行）を生成する。
pub fn new_lyric_input(window: &mut Window, cx: &mut App) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx).placeholder("歌詞（IME 入力）"))
}

/// 歌詞入力欄の現在値を取り出す。
pub fn lyric_input_value(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().to_string()
}
