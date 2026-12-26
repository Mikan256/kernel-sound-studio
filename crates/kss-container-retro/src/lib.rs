//! Retro 拡張コンテナ（ヘッドレス状態＋エンジン接続）。
//!
//! T13 の範囲:
//! - ピアノロール MIDI 編集（DAW コンテナの編集モデルを再利用し Undo/Redo 対応）
//! - SFZ 音源（外部 `sfizz_render` によるオフラインレンダをエンジンへ接続）
//! - ビット低減 FX（既定で 8 bit / 半サンプルレート、切替・パラメータ変更可能）
//!
//! UI 非依存（GPUI 型を含まない）。

pub mod pattern;

use std::any::Any;
use std::path::{Path, PathBuf};

use kss_container_api::{Container, ContainerManifest, HostContext, RETRO_EDITOR_MANIFEST};
use kss_container_daw::{
    BitReductionParams, DawState, NoteRect, PianoRollNote, PianoRollViewport, PluginStateRecord,
    apply_bit_reduction, layout_notes,
};
use kss_core::{ClipId, Document, NoteId, TickPos};
use kss_engine::{AudioBuffer, Playback, render_sfz_offline_ex};

pub use pattern::{PATTERN_STEPS, PatternLiveEvent, PatternStep, StepPattern};

/// 状態操作の結果型（表示用文字列）。
pub type Result<T> = std::result::Result<T, String>;

/// Retro コンテナの状態本体。
///
/// 編集モデルとビット低減は [`DawState`] を再利用し、SFZ 音源設定と
/// Retro 既定のビット低減を持つ。
pub struct RetroState {
    inner: DawState,
    pattern: StepPattern,
    pattern_selected_step: usize,
}

impl std::fmt::Debug for RetroState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RetroState")
            .field("selected_clip", &self.selected_clip())
            .field("selected_note", &self.selected_note())
            .field("sfz_path", &self.sfz_path())
            .field("bit_reduction", &self.bit_reduction())
            .finish_non_exhaustive()
    }
}

impl RetroState {
    /// 空ドキュメント（48 kHz / 120 BPM）＋空の MIDI クリップで作る。
    /// ビット低減は既定で有効（8 bit / 24 kHz）。
    pub fn new() -> Self {
        let mut state = Self {
            inner: DawState::new(),
            pattern: StepPattern::new(),
            pattern_selected_step: 0,
        };
        let sr = state.sample_rate();
        let _ = state.inner.set_bit_reduction(Some(BitReductionParams {
            bit_depth: 8,
            target_sample_rate: (sr / 2).max(1),
        }));
        state
    }

    /// 既存の [`DawState`] から作る（テスト・埋め込み用）。
    pub fn with_daw_state(inner: DawState) -> Self {
        Self {
            inner,
            pattern: StepPattern::new(),
            pattern_selected_step: 0,
        }
    }

    /// ドキュメント参照。
    pub fn document(&self) -> &Document {
        self.inner.document()
    }

    /// ドキュメント差し替え（SFZ 設定・ビット低減は保持）。
    pub fn replace_document(&mut self, document: Document) -> Result<()> {
        self.inner.replace_document(document)
    }

    /// サンプルレート（Hz）。
    pub fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }

    /// 最近のエラー。
    pub fn last_error(&self) -> Option<&str> {
        self.inner.last_error()
    }

    // ---- ピアノロール MIDI 編集 ----

    /// 新しい MIDI クリップを作成して選択する。
    pub fn create_midi_clip(&mut self, name: &str) -> Result<ClipId> {
        self.inner.create_midi_clip(name)
    }

    /// 編集対象の MIDI クリップを返す（無ければ作成する）。
    pub fn ensure_midi_clip(&mut self) -> Result<ClipId> {
        self.inner.ensure_midi_clip()
    }

    /// 選択中の MIDI クリップ。
    pub fn selected_clip(&self) -> Option<ClipId> {
        self.inner.selected_clip()
    }

    /// 選択中のノート。
    pub fn selected_note(&self) -> Option<NoteId> {
        self.inner.selected_note()
    }

    /// ノートを選択する。
    pub fn select_note(&mut self, id: Option<NoteId>) -> Result<()> {
        self.inner.select_note(id)
    }

    /// ノートを選択解除する。
    pub fn clear_selection(&mut self) {
        self.inner.clear_selection();
    }

    /// 選択中クリップのノート一覧。
    pub fn notes(&self) -> Vec<PianoRollNote> {
        self.inner.notes()
    }

    /// ノート 1 件を取得する。
    pub fn note(&self, id: NoteId) -> Option<PianoRollNote> {
        self.inner.note(id)
    }

    /// ノートを追加する（Undo 対象）。
    pub fn add_note(
        &mut self,
        start_tick: TickPos,
        length_ticks: u64,
        pitch: u8,
        velocity: u8,
    ) -> Result<NoteId> {
        self.inner
            .add_note(start_tick, length_ticks, pitch, velocity)
    }

    /// ノートを更新する（Undo 対象）。
    pub fn update_note(
        &mut self,
        id: NoteId,
        start_tick: TickPos,
        length_ticks: u64,
        pitch: u8,
        velocity: u8,
    ) -> Result<()> {
        self.inner
            .update_note(id, start_tick, length_ticks, pitch, velocity)
    }

    /// ノートを移動する。
    pub fn move_note(&mut self, id: NoteId, start_tick: TickPos, pitch: u8) -> Result<()> {
        self.inner.move_note(id, start_tick, pitch)
    }

    /// ノートの長さを変更する。
    pub fn resize_note(&mut self, id: NoteId, length_ticks: u64) -> Result<()> {
        self.inner.resize_note(id, length_ticks)
    }

    /// ノートのベロシティを変更する。
    pub fn set_velocity(&mut self, id: NoteId, velocity: u8) -> Result<()> {
        self.inner.set_velocity(id, velocity)
    }

    /// ノートを削除する（Undo 対象）。
    pub fn delete_note(&mut self, id: NoteId) -> Result<()> {
        self.inner.delete_note(id)
    }

    /// 選択中ノートを削除する。
    pub fn delete_selected_note(&mut self) -> Result<()> {
        self.inner.delete_selected_note()
    }

    /// Undo する。
    pub fn undo(&mut self) -> Result<String> {
        self.inner.undo()
    }

    /// Redo する。
    pub fn redo(&mut self) -> Result<String> {
        self.inner.redo()
    }

    /// Undo 可能か。
    pub fn can_undo(&self) -> bool {
        self.inner.can_undo()
    }

    /// Redo 可能か。
    pub fn can_redo(&self) -> bool {
        self.inner.can_redo()
    }

    /// ピアノロールの表示矩形へ写像する。
    pub fn layout_notes(&self, viewport: &PianoRollViewport) -> Vec<NoteRect> {
        layout_notes(&self.notes(), viewport)
    }

    // ---- SFZ 音源 ----

    /// 現在の SFZ パス（未指定なら `None`）。
    pub fn sfz_path(&self) -> Option<&Path> {
        self.inner.sfz_path()
    }

    /// SFZ 音源を設定する。未指定・存在しないファイルは明示エラー。
    pub fn set_sfz_path(&mut self, path: impl AsRef<Path>) -> Result<()> {
        self.inner.set_sfz_path(path)
    }

    /// SFZ 音源の設定を解除する。
    pub fn clear_sfz_path(&mut self) {
        self.inner.clear_sfz_path();
    }

    /// プロジェクト復元用に SFZ パスを設定する（存在検証なし）。
    pub fn restore_sfz_path(&mut self, path: Option<PathBuf>) {
        self.inner.restore_sfz_path(path);
    }

    /// 最後に保存されたプラグイン状態キャッシュのレコード列（共有参照用）。
    pub fn plugin_state_records_cached(&self) -> Vec<PluginStateRecord> {
        self.inner.plugin_state_records_cached()
    }

    /// レコード列からプラグインチェーンと状態を復元する。
    pub fn restore_plugin_chain(&mut self, records: &[PluginStateRecord]) -> Result<()> {
        self.inner.restore_plugin_chain(records)
    }

    // ---- ビット低減 FX ----

    /// ビット低減 FX を設定する（`None` で解除）。
    pub fn set_bit_reduction(&mut self, params: Option<BitReductionParams>) -> Result<()> {
        self.inner.set_bit_reduction(params)
    }

    /// 現在のビット低減パラメータ。
    pub fn bit_reduction(&self) -> Option<BitReductionParams> {
        self.inner.bit_reduction()
    }

    // ---- 再生 / オフラインレンダ ----

    /// Playback を構築する。ノートがあるのに SFZ 未指定なら明示エラー。
    pub fn build_playback(&mut self) -> Result<Playback> {
        self.inner.build_playback()
    }

    /// Playback の再構築が必要か。
    pub fn playback_dirty(&self) -> bool {
        self.inner.playback_dirty()
    }

    /// SFZ 音源（必要なら `sfizz_render` 実行）＋ビット低減込みのオフラインレンダ。
    pub fn render_preview_buffer(&self, frames: u64) -> Result<AudioBuffer> {
        self.inner.render_preview_buffer(frames)
    }

    // ---- ステップ／パターン入力 ----

    /// 現在のパターン。
    pub fn pattern(&self) -> &StepPattern {
        &self.pattern
    }

    /// 選択中のパターンステップ番号（ノート/ベロシティ編集の対象）。
    pub fn pattern_selected_step(&self) -> usize {
        self.pattern_selected_step
    }

    /// 選択中のパターンステップを設定する（範囲外はエラー）。
    pub fn set_pattern_selected_step(&mut self, index: usize) -> Result<()> {
        if index >= PATTERN_STEPS {
            return Err(format!("pattern step index {index} out of range (0..16)"));
        }
        self.pattern_selected_step = index;
        Ok(())
    }

    /// ステップの ON/OFF を反転する（パターン Undo 対象）。
    pub fn pattern_toggle(&mut self, index: usize) -> Result<bool> {
        self.pattern.toggle(index)
    }

    /// ステップのノート番号を設定する（パターン Undo 対象）。
    pub fn pattern_set_note(&mut self, index: usize, note: u8) -> Result<()> {
        self.pattern.set_note(index, note)
    }

    /// ステップのベロシティを設定する（パターン Undo 対象）。
    pub fn pattern_set_velocity(&mut self, index: usize, velocity: u8) -> Result<()> {
        self.pattern.set_velocity(index, velocity)
    }

    /// 全ステップを OFF にする（パターン Undo 対象）。
    pub fn pattern_clear(&mut self) {
        self.pattern.clear();
    }

    /// パターンの Undo 可否。
    pub fn pattern_can_undo(&self) -> bool {
        self.pattern.can_undo()
    }

    /// パターンの Redo 可否。
    pub fn pattern_can_redo(&self) -> bool {
        self.pattern.can_redo()
    }

    /// パターンを Undo する。
    pub fn pattern_undo(&mut self) -> bool {
        self.pattern.undo()
    }

    /// パターンを Redo する。
    pub fn pattern_redo(&mut self) -> bool {
        self.pattern.redo()
    }

    /// プロジェクト復元用にパターンを差し替える（履歴は空に戻る）。
    pub fn restore_pattern(&mut self, pattern: StepPattern) {
        self.pattern = pattern;
    }

    /// パターンのループ回数分の総フレーム数。
    pub fn pattern_frames(&self, loops: usize) -> u64 {
        self.pattern.loop_samples(self.sample_rate()) * loops.max(1) as u64
    }

    /// パターンを SFZ 音源でオフラインレンダして試聴バッファを得る。
    ///
    /// CLAP ワーカー（`sfizz.clap`）を優先し、利用不可時は `sfizz_render`
    /// へフォールバックする。ビット低減 FX が有効な場合は後段で適用する。
    /// SFZ 未指定・レンダラ不在は明示エラー。テストは
    /// [`Self::render_pattern_preview_outcome`] でバックエンドも取得できる。
    pub fn render_pattern_preview(&self, loops: usize) -> Result<AudioBuffer> {
        Ok(self.render_pattern_preview_outcome(loops)?.buffer)
    }

    /// バックエンド情報付きのパターン試聴レンダ。
    pub fn render_pattern_preview_outcome(
        &self,
        loops: usize,
    ) -> Result<kss_engine::SfzRenderOutcome> {
        let sfz_path = self
            .sfz_path()
            .ok_or_else(|| {
                "SFZ 音源が未指定です（パターン試聴には .sfz の設定が必要です）".to_string()
            })?
            .to_path_buf();
        let loops = loops.max(1);
        let events = self.pattern.to_midi_events(self.sample_rate(), loops, 0.9);
        let frames = self.pattern_frames(loops);
        let outcome = render_sfz_offline_ex(&sfz_path, self.sample_rate(), 2, &events, frames)
            .map_err(|e| e.to_string())?;
        let buffer = match self.bit_reduction() {
            Some(params) => {
                apply_bit_reduction(&outcome.buffer, &params).map_err(|e| e.to_string())?
            }
            None => outcome.buffer.clone(),
        };
        Ok(kss_engine::SfzRenderOutcome {
            buffer,
            backend: outcome.backend,
            state: outcome.state,
        })
    }

    /// ライブ試聴（画面鍵盤/MIDI 経路）へ投入するパターンスケジュール。
    ///
    /// SFZ の完全リアルタイム発音は CLAP 長寿命ワーカー未整備のため、
    /// ライブ試聴キューへは簡易シンセ発音として投入し、SFZ 音そのものは
    /// [`Self::render_pattern_preview`] のオフラインレンダで確認する
    /// （ADR-0009 の残課題参照）。
    pub fn pattern_live_schedule(&self, loops: usize) -> Vec<PatternLiveEvent> {
        self.pattern
            .to_live_schedule(self.sample_rate(), loops, 0.9, 0)
    }
}

impl Default for RetroState {
    fn default() -> Self {
        Self::new()
    }
}

/// `kss-container-api` の契約に載せた Retro コンテナ。
pub struct RetroContainer {
    state: RetroState,
    initialized: bool,
    init_count: u32,
}

impl std::fmt::Debug for RetroContainer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RetroContainer")
            .field("state", &self.state)
            .field("initialized", &self.initialized)
            .field("init_count", &self.init_count)
            .finish()
    }
}

impl RetroContainer {
    /// 空の Retro 状態で作る。
    pub fn new() -> Self {
        Self {
            state: RetroState::new(),
            initialized: false,
            init_count: 0,
        }
    }

    /// 状態を指定して作る。
    pub fn with_state(state: RetroState) -> Self {
        Self {
            state,
            initialized: false,
            init_count: 0,
        }
    }

    /// 状態参照。
    pub fn state(&self) -> &RetroState {
        &self.state
    }

    /// 状態可変参照。
    pub fn state_mut(&mut self) -> &mut RetroState {
        &mut self.state
    }

    /// 初期化済みか。
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// 初期化回数。
    pub fn init_count(&self) -> u32 {
        self.init_count
    }
}

impl Default for RetroContainer {
    fn default() -> Self {
        Self::new()
    }
}

impl Container for RetroContainer {
    fn manifest(&self) -> &'static ContainerManifest {
        &RETRO_EDITOR_MANIFEST
    }

    fn init(&mut self, _ctx: &HostContext) -> std::result::Result<(), String> {
        self.initialized = true;
        self.init_count += 1;
        Ok(())
    }

    fn on_deactivate(&mut self) {
        self.initialized = false;
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
