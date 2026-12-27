//! Retro 互換レイヤー（T37: DAW へ統合済み）。
//!
//! 16 ステップパターン・SFZ 音源・ビット低減・MIDI 編集は
//! [`kss_container_daw::DawState`] / [`kss_container_daw::DawContainer`] が
//! 単一状態として所有する。このクレートは旧 API 名（`RetroState` /
//! `RetroContainer`）の薄いエイリアスと再エクスポートだけを提供し、
//! 実装重複・別状態・循環依存を持たない。

pub use kss_container_daw::pattern;
pub use kss_container_daw::{
    BitReductionParams, DawContainer, DawState, NoteRect, PATTERN_STEPS, PatternLiveEvent,
    PatternStep, PianoRollNote, PianoRollViewport, PluginStateRecord, StepPattern,
    apply_bit_reduction, layout_notes,
};

/// 後方互換の状態エイリアス（実体は単一の [`DawState`]）。
pub type RetroState = DawState;
/// 後方互換のコンテナエイリアス（実体は単一の [`DawContainer`]）。
pub type RetroContainer = DawContainer;
/// 状態操作の結果型（互換）。
pub type Result<T> = std::result::Result<T, String>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retro_alias_is_single_daw_state_with_default_bit_reduction_and_pattern() {
        let mut state = RetroState::new();
        assert!(state.bit_reduction().is_some());
        assert_eq!(state.pattern().steps().len(), PATTERN_STEPS);
        state.pattern_toggle(0).unwrap();
        assert!(state.pattern().steps()[0].on);
        assert!(state.pattern_undo());
        assert!(!state.pattern().steps()[0].on);
        let container = RetroContainer::with_state(state);
        assert_eq!(container.state().pattern().steps().len(), PATTERN_STEPS);
    }
}
