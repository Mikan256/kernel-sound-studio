//! Kernel Sound Studio アプリシェルのヘッドレス状態。
//!
//! GPUI を開かずにテストできる部分: プロファイル管理（マニフェスト駆動）、
//! コンテナの遅延初期化、コマンド／ショートカットのルーティング、
//! 共有選択・トランスポートの同期。GPUI の描画は [`ui`] モジュールが担う。

pub mod project;
pub mod ui;

use std::fmt;

use kss_audio_editor::{AudioEditorContainer, AudioEditorState};
use kss_audio_output::{BlockSource, OutputKind, OutputSnapshot, RealTimeOutput};
use kss_container_api::{
    AUDIO_EDITOR, ContainerHost, ContainerId, DAW_EDITOR, ProfileId, RETRO_EDITOR, SCORE_EDITOR,
    Selection, ThemeRef, TransportSnapshot,
};
use kss_container_daw::{
    BitReducer, BitReductionParams, DawContainer, DawState, builtin_descriptor,
};
use kss_container_retro::{RetroContainer, RetroState};
use kss_container_score::{ScoreEditorContainer, ScoreEditorState};
use kss_core::{SamplePos, TickPos};
use kss_engine::Playback;

/// シェル状態の結果型（表示用文字列エラー）。
pub type Result<T> = std::result::Result<T, String>;

/// 実時間出力に接続中の音源の種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputSourceKind {
    Audio,
    Daw,
    Retro,
    Score,
}

/// MIDI / SFZ ドキュメントの Playback にビット低減 FX を後段適用する音源。
struct MidiBlockSource {
    playback: Playback,
    reducer: Option<BitReducer>,
}

impl BlockSource for MidiBlockSource {
    fn process_block(&mut self, out: &mut [f32], frames: usize) -> std::result::Result<(), String> {
        self.playback
            .process_block(out, frames)
            .map_err(|e| e.to_string())?;
        if let Some(reducer) = self.reducer.as_mut() {
            reducer.process_in_place(out, 2)?;
        }
        Ok(())
    }

    fn position(&self) -> SamplePos {
        self.playback.position()
    }

    fn is_playing(&self) -> bool {
        self.playback.transport().is_playing()
    }

    fn play(&mut self) {
        self.playback.play();
    }

    fn stop(&mut self) {
        self.playback.stop();
    }

    fn seek(&mut self, position: SamplePos) {
        self.playback.seek(position);
        if let Some(reducer) = self.reducer.as_mut() {
            reducer.reset();
        }
    }

    fn set_loop(
        &mut self,
        range: Option<(SamplePos, SamplePos)>,
    ) -> std::result::Result<(), String> {
        self.playback.set_loop(range).map_err(|e| e.to_string())
    }

    fn loop_range(&self) -> Option<(SamplePos, SamplePos)> {
        self.playback.transport().loop_range()
    }

    fn sample_rate(&self) -> u32 {
        self.playback.engine().sample_rate()
    }

    fn channels(&self) -> u16 {
        self.playback.engine().channels()
    }

    fn total_samples(&self) -> i64 {
        self.playback.total_samples()
    }
}

/// アプリシェルの状態（プロファイル＋ホスト）。
#[derive(Debug)]
pub struct ShellState {
    host: ContainerHost,
    daw_saved_plugin_states: usize,
    output: Option<RealTimeOutput>,
    output_source: Option<OutputSourceKind>,
    last_output_position: i64,
}

impl ShellState {
    /// ファクトリだけを登録し、プロファイルは未有効化の状態で作る。
    pub fn without_profile() -> Self {
        let mut host = ContainerHost::new();
        host.register_with_id(AUDIO_EDITOR, || {
            AudioEditorContainer::with_demo_tone().unwrap_or_else(|_| AudioEditorContainer::new())
        });
        host.register_with_id(DAW_EDITOR, DawContainer::new);
        host.register_with_id(SCORE_EDITOR, ScoreEditorContainer::new);
        host.register_with_id(RETRO_EDITOR, RetroContainer::new);
        Self {
            host,
            daw_saved_plugin_states: 0,
            output: None,
            output_source: None,
            last_output_position: 0,
        }
    }

    /// 指定プロファイルを有効化し、そのコンテナだけを初期化して起動する。
    pub fn new(profile: ProfileId) -> Result<Self> {
        let mut state = Self::without_profile();
        state.activate_profile(profile)?;
        Ok(state)
    }

    /// コンテナホストへの参照。
    pub fn host(&self) -> &ContainerHost {
        &self.host
    }

    /// コンテナホストへの可変参照。
    pub fn host_mut(&mut self) -> &mut ContainerHost {
        &mut self.host
    }

    /// アクティブなプロファイル。
    pub fn profile(&self) -> Option<ProfileId> {
        self.host.active_profile()
    }

    /// プロファイルを切り替える（マニフェスト駆動・遅延初期化）。
    ///
    /// 新プロファイルに含まれないコンテナは破棄され、
    /// 含まれるコンテナだけが初期化される。
    pub fn activate_profile(&mut self, profile: ProfileId) -> Result<()> {
        if let Some(out) = &self.output {
            out.stop();
            out.clear_source();
        }
        self.output_source = None;
        self.last_output_position = 0;
        self.host
            .activate_profile(profile)
            .map_err(|e| e.to_string())?;
        self.host
            .ensure_profile_containers()
            .map_err(|e| e.to_string())?;
        self.daw_saved_plugin_states = 0;
        self.sync_from_audio();
        Ok(())
    }

    /// 初期化済みコンテナ ID 一覧。
    pub fn initialized_ids(&self) -> Vec<ContainerId> {
        self.host.initialized_ids().to_vec()
    }

    /// ロード済み資産名。
    pub fn loaded_assets(&self) -> Vec<&'static str> {
        self.host.loaded_assets()
    }

    /// テーマ参照。
    pub fn theme(&self) -> ThemeRef {
        self.host.theme()
    }

    /// テーマを設定する。
    pub fn set_theme(&mut self, theme: ThemeRef) {
        self.host.set_theme(theme);
    }

    /// 音声編集コンテナの状態（初期化済みの場合のみ）。
    pub fn audio_state(&self) -> Option<&AudioEditorState> {
        self.host
            .get_ref_as::<AudioEditorContainer>(AUDIO_EDITOR)
            .map(|c| c.state())
    }

    fn audio_state_mut(&mut self) -> Option<&mut AudioEditorState> {
        self.host
            .get_as::<AudioEditorContainer>(AUDIO_EDITOR)
            .map(|c| c.state_mut())
    }

    /// DAW 拡張コンテナの状態（初期化済みの場合のみ）。
    pub fn daw_state(&self) -> Option<&DawState> {
        self.host
            .get_ref_as::<DawContainer>(DAW_EDITOR)
            .map(|c| c.state())
    }

    /// DAW プラグインの状態保存件数（直近の `daw.save_plugin_state` 実行結果）。
    pub fn daw_saved_plugin_states(&self) -> usize {
        self.daw_saved_plugin_states
    }

    /// DAW 拡張コンテナの状態への可変参照（初期化済みの場合のみ）。
    pub fn daw_state_mut(&mut self) -> Option<&mut DawState> {
        self.host
            .get_as::<DawContainer>(DAW_EDITOR)
            .map(|c| c.state_mut())
    }

    /// Retro コンテナの状態（初期化済みの場合のみ）。
    pub fn retro_state(&self) -> Option<&RetroState> {
        self.host
            .get_ref_as::<RetroContainer>(RETRO_EDITOR)
            .map(|c| c.state())
    }

    /// Retro コンテナの状態への可変参照（初期化済みの場合のみ）。
    pub fn retro_state_mut(&mut self) -> Option<&mut RetroState> {
        self.host
            .get_as::<RetroContainer>(RETRO_EDITOR)
            .map(|c| c.state_mut())
    }

    /// 譜面コンテナの状態（初期化済みの場合のみ）。
    pub fn score_state(&self) -> Option<&ScoreEditorState> {
        self.host
            .get_ref_as::<ScoreEditorContainer>(SCORE_EDITOR)
            .map(|c| c.state())
    }

    /// 譜面コンテナの状態への可変参照（初期化済みの場合のみ）。
    pub fn score_state_mut(&mut self) -> Option<&mut ScoreEditorState> {
        self.host
            .get_as::<ScoreEditorContainer>(SCORE_EDITOR)
            .map(|c| c.state_mut())
    }

    /// コマンド ID のショートカット文字列（マニフェスト由来）。
    pub fn shortcut_for(&self, command_id: &str) -> Option<&'static str> {
        self.host
            .commands_for_active_profile()
            .into_iter()
            .find(|(_, c)| c.id == command_id)
            .and_then(|(_, c)| c.shortcut)
    }

    /// 実時間オーディオ出力を接続する（未接続時は従来のバッファプレビュー）。
    pub fn attach_audio_output(&mut self, output: RealTimeOutput) {
        self.output = Some(output);
    }

    /// 実時間オーディオ出力を外して返す（再生は停止する）。
    pub fn detach_audio_output(&mut self) -> Option<RealTimeOutput> {
        if let Some(out) = &self.output {
            out.stop();
            out.clear_source();
        }
        self.output_source = None;
        self.last_output_position = 0;
        self.output.take()
    }

    /// 接続中の出力の種別。
    pub fn audio_output_kind(&self) -> Option<&OutputKind> {
        self.output.as_ref().map(|o| o.kind())
    }

    /// 接続中の出力のスナップショット。
    pub fn audio_output_snapshot(&self) -> Option<OutputSnapshot> {
        self.output.as_ref().map(|o| o.snapshot())
    }

    /// 実時間出力の状態を共有トランスポートと譜面カーソルへ同期する。
    pub fn sync_from_output(&mut self) {
        let Some(snap) = self.audio_output_snapshot() else {
            return;
        };
        self.last_output_position = snap.position.get();
        self.host.set_transport(TransportSnapshot {
            position: snap.position,
            playing: snap.playing,
            loop_range: snap.loop_range,
        });
        let selection = self
            .audio_state()
            .map(|a| a.selection())
            .unwrap_or_else(Selection::empty);
        self.host.set_selection(selection);
        if let Some(score) = self.score_state_mut() {
            // playing を先に同期してから位置を更新し、再生追従が効くようにする。
            score.sync_playing(snap.playing);
            score.set_playback_sample(snap.position);
        }
    }

    /// 現在のコンテナから音源を作り、実時間出力へ接続し直す。
    ///
    /// 優先順位は DAW（ノートがある場合）→ 音声編集 → 譜面。
    /// 既存音源があれば位置・再生状態・ループを引き継ぐ。
    fn push_output_source(&mut self, autoplay: bool) -> Result<()> {
        let prev = match &self.output {
            Some(out) => out.snapshot(),
            None => return Ok(()),
        };
        let daw_has_notes = self
            .daw_state()
            .map(|d| !d.notes().is_empty())
            .unwrap_or(false);
        let retro_has_notes = self
            .retro_state()
            .map(|r| !r.notes().is_empty())
            .unwrap_or(false);
        let (mut source, kind): (Box<dyn BlockSource>, OutputSourceKind) = if daw_has_notes {
            let state = self
                .daw_state_mut()
                .ok_or("daw container not initialized")?;
            let playback = state.build_playback()?;
            let reducer = state
                .bit_reduction()
                .and_then(|params| BitReducer::new(params, state.sample_rate()).ok());
            (
                Box::new(MidiBlockSource { playback, reducer }),
                OutputSourceKind::Daw,
            )
        } else if retro_has_notes {
            let state = self
                .retro_state_mut()
                .ok_or("retro container not initialized")?;
            let playback = state.build_playback()?;
            let reducer = state
                .bit_reduction()
                .and_then(|params| BitReducer::new(params, state.sample_rate()).ok());
            (
                Box::new(MidiBlockSource { playback, reducer }),
                OutputSourceKind::Retro,
            )
        } else if let Some(state) = self.audio_state_mut() {
            (Box::new(state.take_playback()?), OutputSourceKind::Audio)
        } else if let Some(state) = self.score_state_mut() {
            (Box::new(state.build_playback()?), OutputSourceKind::Score)
        } else {
            return Err("no playback container initialized".into());
        };
        if prev.has_source {
            source.seek(prev.position);
            let _ = source.set_loop(prev.loop_range);
            if prev.playing || autoplay {
                source.play();
            }
        } else if autoplay {
            source.play();
        }
        if let Some(out) = &self.output {
            out.set_source(source);
        }
        self.output_source = Some(kind);
        self.last_output_position = prev.position.get();
        Ok(())
    }

    /// 編集で古くなった音源だけを実時間出力へ差し替える（再生中も位置維持）。
    fn refresh_output_source(&mut self) {
        if self.output.is_none() || self.output_source.is_none() {
            return;
        }
        let dirty = match self.output_source {
            Some(OutputSourceKind::Audio) => self
                .audio_state()
                .map(|a| a.needs_rebuild())
                .unwrap_or(false),
            Some(OutputSourceKind::Daw) => self
                .daw_state()
                .map(|d| d.playback_dirty())
                .unwrap_or(false),
            Some(OutputSourceKind::Retro) => self
                .retro_state()
                .map(|r| r.playback_dirty())
                .unwrap_or(false),
            Some(OutputSourceKind::Score) => self
                .score_state()
                .map(|s| s.playback_dirty())
                .unwrap_or(false),
            None => false,
        };
        if dirty {
            let _ = self.push_output_source(false);
        }
    }

    /// コマンド経由の編集後に音源を差し替える。
    fn refresh_output_source_forced(&mut self) {
        if self.output.is_some() && self.output_source.is_some() {
            let _ = self.push_output_source(false);
        }
    }

    /// DAW の SFZ 音源ファイルを設定する（未指定・不在は明示エラー）。
    pub fn set_daw_sfz_file(&mut self, path: &std::path::Path) -> Result<String> {
        let state = self
            .daw_state_mut()
            .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
        state.set_sfz_path(path)?;
        self.refresh_output_source_forced();
        Ok(format!("DAW SFZ 音源: {}", path.display()))
    }

    /// DAW の SFZ 音源設定を解除する。
    pub fn clear_daw_sfz(&mut self) -> Result<String> {
        let state = self
            .daw_state_mut()
            .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
        state.clear_sfz_path();
        self.refresh_output_source_forced();
        Ok("DAW SFZ 音源を解除しました".into())
    }

    /// Retro の SFZ 音源ファイルを設定する（未指定・不在は明示エラー）。
    pub fn set_retro_sfz_file(&mut self, path: &std::path::Path) -> Result<String> {
        let state = self
            .retro_state_mut()
            .ok_or_else(|| "Retro コンテナが初期化されていません".to_string())?;
        state.set_sfz_path(path)?;
        self.refresh_output_source_forced();
        Ok(format!("Retro SFZ 音源: {}", path.display()))
    }

    /// Retro の SFZ 音源設定を解除する。
    pub fn clear_retro_sfz(&mut self) -> Result<String> {
        let state = self
            .retro_state_mut()
            .ok_or_else(|| "Retro コンテナが初期化されていません".to_string())?;
        state.clear_sfz_path();
        self.refresh_output_source_forced();
        Ok("Retro SFZ 音源を解除しました".into())
    }

    /// シークする（実時間出力接続時は出力側、未接続時はプレビュー側）。
    pub fn seek_playback(&mut self, position: SamplePos) -> Result<()> {
        if self.output.is_some() && self.output_source.is_some() {
            if let Some(out) = &self.output {
                out.seek(position);
            }
            self.last_output_position = position.get();
            self.sync_from_output();
            return Ok(());
        }
        if let Some(state) = self.audio_state_mut() {
            state.seek(position)?;
        } else if let Some(state) = self.score_state_mut() {
            state.set_playback_sample(position);
        } else {
            return Err("no playback container initialized".into());
        }
        self.sync_from_audio();
        Ok(())
    }

    /// ループ範囲を設定する（譜面のバッファプレビューには未対応）。
    pub fn set_playback_loop(&mut self, range: Option<(SamplePos, SamplePos)>) -> Result<()> {
        if self.output.is_some() && self.output_source.is_some() {
            if let Some(out) = &self.output {
                out.set_loop(range);
            }
            self.sync_from_output();
            return Ok(());
        }
        if let Some(state) = self.audio_state_mut() {
            state.set_loop(range)?;
        } else {
            return Err("loop not supported by the active preview".into());
        }
        self.sync_from_audio();
        Ok(())
    }

    /// コマンドを実行する（コマンドバス）。
    ///
    /// 対応するコンテナが現在のプロファイルで初期化済みの場合にだけ
    /// 実効し、結果のラベル文字列を返す。
    pub fn execute_command(&mut self, command_id: &str) -> Result<String> {
        let result = self.execute_command_inner(command_id);
        if result.is_ok()
            && matches!(
                command_id,
                "audio.trim_end"
                    | "audio.apply_fade"
                    | "audio.undo"
                    | "audio.redo"
                    | "score.new"
                    | "score.undo"
                    | "score.redo"
                    | "score.add_note"
                    | "score.delete_note"
                    | "score.paste_note"
                    | "score.add_part"
                    | "score.remove_part"
                    | "score.add_measure"
                    | "score.remove_measure"
                    | "score.nudge_left"
                    | "score.nudge_right"
                    | "daw.add_note"
                    | "daw.delete_note"
                    | "daw.undo"
                    | "daw.redo"
                    | "daw.toggle_bit_reduction"
                    | "daw.clear_sfz"
                    | "retro.add_note"
                    | "retro.delete_note"
                    | "retro.undo"
                    | "retro.redo"
                    | "retro.toggle_bit_reduction"
                    | "retro.clear_sfz"
            )
        {
            self.refresh_output_source_forced();
        }
        result
    }

    fn execute_command_inner(&mut self, command_id: &str) -> Result<String> {
        match command_id {
            "transport.play" => {
                if self.output.is_some() {
                    self.push_output_source(true)?;
                    self.sync_from_output();
                    return Ok("再生".into());
                }
                if let Some(state) = self.audio_state_mut() {
                    state.play()?;
                } else if let Some(state) = self.score_state_mut() {
                    state.play();
                } else {
                    return Err("no playback container initialized".into());
                }
                self.sync_from_audio();
                Ok("再生".into())
            }
            "transport.stop" => {
                if self.output.is_some() {
                    if let Some(out) = &self.output {
                        out.stop_and_wait(std::time::Duration::from_secs(1));
                    }
                    self.sync_from_output();
                    return Ok("停止".into());
                }
                if let Some(state) = self.audio_state_mut() {
                    state.stop()?;
                } else if let Some(state) = self.score_state_mut() {
                    state.stop();
                } else {
                    return Err("no playback container initialized".into());
                }
                self.sync_from_audio();
                Ok("停止".into())
            }
            "audio.undo" | "score.undo" => {
                if let Some(state) = self.audio_state_mut() {
                    let label = state.undo()?;
                    self.sync_from_audio();
                    Ok(label)
                } else if let Some(state) = self.score_state_mut() {
                    let label = state.undo()?;
                    self.sync_from_audio();
                    Ok(label)
                } else {
                    Err("audio editor not initialized".into())
                }
            }
            "audio.redo" | "score.redo" => {
                if let Some(state) = self.audio_state_mut() {
                    let label = state.redo()?;
                    self.sync_from_audio();
                    Ok(label)
                } else if let Some(state) = self.score_state_mut() {
                    let label = state.redo()?;
                    self.sync_from_audio();
                    Ok(label)
                } else {
                    Err("audio editor not initialized".into())
                }
            }
            "audio.trim_end" => {
                let (state, sr) = {
                    let s = self
                        .audio_state_mut()
                        .ok_or("audio editor not initialized")?;
                    let sr = s.sample_rate() as u64 / 10;
                    (s, sr)
                };
                state.trim_end_by(sr)?;
                self.sync_from_audio();
                Ok("末尾をトリム".into())
            }
            "audio.apply_fade" => {
                let state = self
                    .audio_state_mut()
                    .ok_or("audio editor not initialized")?;
                state.apply_fade_ms(100)?;
                self.sync_from_audio();
                Ok("フェードを適用".into())
            }
            "daw.add_note" => {
                let state = self
                    .daw_state_mut()
                    .ok_or("daw container not initialized")?;
                let start = state
                    .notes()
                    .iter()
                    .map(|n| n.end_tick().get())
                    .max()
                    .unwrap_or(0);
                state.add_note(TickPos(start), 480, 60, 100)?;
                Ok("ノート追加".into())
            }
            "daw.delete_note" => {
                let state = self
                    .daw_state_mut()
                    .ok_or("daw container not initialized")?;
                state.delete_selected_note()?;
                Ok("ノート削除".into())
            }
            "daw.undo" => {
                let state = self
                    .daw_state_mut()
                    .ok_or("daw container not initialized")?;
                let label = state.undo()?;
                Ok(label)
            }
            "daw.redo" => {
                let state = self
                    .daw_state_mut()
                    .ok_or("daw container not initialized")?;
                let label = state.redo()?;
                Ok(label)
            }
            "daw.toggle_bit_reduction" => {
                let state = self
                    .daw_state_mut()
                    .ok_or("daw container not initialized")?;
                if state.bit_reduction().is_some() {
                    state.set_bit_reduction(None)?;
                    Ok("ビット低減 OFF".into())
                } else {
                    let sr = state.sample_rate();
                    state.set_bit_reduction(Some(BitReductionParams {
                        bit_depth: 8,
                        target_sample_rate: (sr / 2).max(1),
                    }))?;
                    Ok("ビット低減 ON".into())
                }
            }
            "daw.insert_plugin" => {
                let state = self
                    .daw_state_mut()
                    .ok_or("daw container not initialized")?;
                let desc =
                    builtin_descriptor("mock.clap.gain").ok_or("builtin mock plugin missing")?;
                let id = state.load_plugin(&desc)?;
                Ok(format!("プラグイン挿入 {id}"))
            }
            "daw.save_plugin_state" => {
                let state = self
                    .daw_state_mut()
                    .ok_or("daw container not initialized")?;
                let records = state.plugin_state_records()?;
                self.daw_saved_plugin_states = records.len();
                Ok(format!("プラグイン状態保存 {} 件", records.len()))
            }
            "daw.recover_plugin" => {
                let state = self
                    .daw_state_mut()
                    .ok_or("daw container not initialized")?;
                let ids = state.plugin_chain().to_vec();
                let mut recovered = 0usize;
                for id in ids {
                    if state.recover_plugin(id)? {
                        recovered += 1;
                    }
                }
                Ok(format!("プラグイン復旧 {recovered} 件"))
            }
            "daw.clear_sfz" => self.clear_daw_sfz(),
            "score.open" => {
                if self.host.is_initialized(SCORE_EDITOR) {
                    Ok("譜面を開く".into())
                } else {
                    Err("container score-editor is not initialized".into())
                }
            }
            "score.new" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                state.reset_new_score();
                Ok("新しい譜面".into())
            }
            "score.add_part" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                let n = state.score().part_count() + 1;
                let name = format!("Part {n}");
                let abbr = format!("P{n}.");
                let id = state.add_part(&name, Some(&abbr), 1)?;
                Ok(format!("パートを追加 ({})", id.as_u64()))
            }
            "score.remove_part" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                let id = state.active_part_id()?;
                state.remove_part(id)?;
                Ok(format!("パートを削除 ({})", id.as_u64()))
            }
            "score.next_part" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                let ids: Vec<_> = state.score().parts().map(|p| p.id()).collect();
                if ids.is_empty() {
                    return Err("score has no part".into());
                }
                let pos = state
                    .active_part()
                    .and_then(|cur| ids.iter().position(|id| *id == cur))
                    .unwrap_or(usize::MAX);
                let next = if pos == usize::MAX {
                    0
                } else {
                    (pos + 1) % ids.len()
                };
                state.set_active_part(ids[next])?;
                Ok(format!("パート切替 ({}/{})", next + 1, ids.len()))
            }
            "score.add_note" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                state.insert_at_cursor()?;
                Ok("音符を追加".into())
            }
            "score.delete_note" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                state.delete_selected()?;
                Ok("音符を削除".into())
            }
            "score.select_prev" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                state.select_step(-1)?;
                Ok("前の音符".into())
            }
            "score.select_next" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                state.select_step(1)?;
                Ok("次の音符".into())
            }
            "score.toggle_rest" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                let next = !state.input_is_rest();
                state.set_input_rest(next);
                Ok(if next {
                    "休符入力".into()
                } else {
                    "音符入力".into()
                })
            }
            "score.copy_note" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                let id = state.copy_selected()?;
                Ok(format!("音符をコピー ({})", id.as_u64()))
            }
            "score.paste_note" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                let id = state.paste_at_cursor()?;
                Ok(format!("音符を貼付け ({})", id.as_u64()))
            }
            "score.add_measure" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                let id = state.add_measure()?;
                Ok(format!("小節を追加 ({})", id.as_u64()))
            }
            "score.remove_measure" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                let id = state.remove_selected_measure()?;
                Ok(format!("小節を削除 ({})", id.as_u64()))
            }
            "score.prev_page" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                Ok(format!("前ページ (p. {})", state.prev_page() + 1))
            }
            "score.next_page" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                Ok(format!("次ページ (p. {})", state.next_page() + 1))
            }
            "score.follow_playback" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                state.follow_playback_cursor();
                Ok(format!("再生カーソルへ追従 (p. {})", state.view().page + 1))
            }
            "score.nudge_left" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                state.nudge_selected_offset(-(kss_core::PPQ / 4))?;
                Ok("選択音符を左へ移動".into())
            }
            "score.nudge_right" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                state.nudge_selected_offset(kss_core::PPQ / 4)?;
                Ok("選択音符を右へ移動".into())
            }
            "retro.open" => {
                if self.host.is_initialized(RETRO_EDITOR) {
                    Ok("Retro（ピアノロール＋SFZ音源＋ビット低減）を開く".into())
                } else {
                    Err("container retro-editor is not initialized".into())
                }
            }
            "retro.add_note" => {
                let state = self
                    .retro_state_mut()
                    .ok_or("retro container not initialized")?;
                let start = state
                    .notes()
                    .iter()
                    .map(|n| n.end_tick().get())
                    .max()
                    .unwrap_or(0);
                state.add_note(TickPos(start), 480, 60, 100)?;
                Ok("Retro ノート追加".into())
            }
            "retro.delete_note" => {
                let state = self
                    .retro_state_mut()
                    .ok_or("retro container not initialized")?;
                state.delete_selected_note()?;
                Ok("Retro ノート削除".into())
            }
            "retro.undo" => {
                let state = self
                    .retro_state_mut()
                    .ok_or("retro container not initialized")?;
                let label = state.undo()?;
                Ok(label)
            }
            "retro.redo" => {
                let state = self
                    .retro_state_mut()
                    .ok_or("retro container not initialized")?;
                let label = state.redo()?;
                Ok(label)
            }
            "retro.toggle_bit_reduction" => {
                let state = self
                    .retro_state_mut()
                    .ok_or("retro container not initialized")?;
                if state.bit_reduction().is_some() {
                    state.set_bit_reduction(None)?;
                    Ok("Retro ビット低減 OFF".into())
                } else {
                    let sr = state.sample_rate();
                    state.set_bit_reduction(Some(BitReductionParams {
                        bit_depth: 8,
                        target_sample_rate: (sr / 2).max(1),
                    }))?;
                    Ok("Retro ビット低減 ON".into())
                }
            }
            "retro.clear_sfz" => self.clear_retro_sfz(),
            _ => Err(format!("unknown command: {command_id}")),
        }
    }

    /// プレビューを `frames` フレーム進める（再生ポンプ／スモーク用）。
    /// リージョン終端へ達したら自動停止する。処理したサンプル数を返す。
    pub fn tick_preview(&mut self, frames: usize) -> Result<usize> {
        if self.output.is_some() && self.output_source.is_some() {
            self.refresh_output_source();
            let prev = self.last_output_position;
            self.sync_from_output();
            let snap = self.audio_output_snapshot().unwrap_or(OutputSnapshot {
                position: SamplePos::ZERO,
                playing: false,
                loop_range: None,
                sample_rate: 48_000,
                channels: 2,
                has_source: false,
                has_error: false,
            });
            // 音声編集の選択リージョン終端で自動停止する（従来動作の維持）。
            if snap.playing
                && self.output_source == Some(OutputSourceKind::Audio)
                && let Some(p) = self.audio_state().and_then(|a| a.selected_region_params())
                && snap.position.get() >= p.end_sample()
            {
                if let Some(out) = &self.output {
                    out.stop();
                }
                self.sync_from_output();
                let now = self.host().transport().position.get();
                return Ok(now.saturating_sub(prev).max(0) as usize);
            }
            let advanced = snap.position.get().saturating_sub(prev).max(0) as usize;
            if advanced > 0 {
                return Ok(advanced);
            }
            return Ok(if snap.playing { frames } else { 0 });
        }
        if let Some(state) = self.audio_state_mut() {
            let out = state.process_preview(frames)?;
            if state.reached_region_end() {
                state.stop()?;
            }
            let n = out.len();
            self.sync_from_audio();
            return Ok(n);
        }
        if let Some(state) = self.score_state_mut() {
            let advanced = state.tick_playback(frames);
            self.sync_from_audio();
            return Ok(advanced * 2);
        }
        Ok(0)
    }

    /// アクティブな再生コンテナから共有選択・トランスポートへ同期する。
    pub fn sync_from_audio(&mut self) {
        if self.output.is_some() {
            self.sync_from_output();
            return;
        }
        if let Some((selection, transport)) = self
            .host
            .get_ref_as::<AudioEditorContainer>(AUDIO_EDITOR)
            .map(|c| (c.state().selection(), c.state().transport_snapshot()))
        {
            self.host.set_selection(selection);
            self.host.set_transport(transport);
            return;
        }
        if let Some(transport) = self
            .host
            .get_ref_as::<ScoreEditorContainer>(SCORE_EDITOR)
            .map(|c| c.state().transport_snapshot())
        {
            self.host.set_selection(Selection::empty());
            self.host.set_transport(transport);
            return;
        }
        self.host.set_selection(Selection::empty());
        self.host.set_transport(TransportSnapshot::stopped());
    }
}

impl fmt::Display for ShellState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.profile() {
            Some(p) => write!(f, "profile={}", p.as_str()),
            None => write!(f, "profile=<none>"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daw_profile_does_not_load_score_assets() {
        let state = ShellState::new(ProfileId::Daw).unwrap();
        assert_eq!(state.profile(), Some(ProfileId::Daw));
        assert!(state.initialized_ids().contains(&AUDIO_EDITOR));
        assert!(!state.host().is_initialized(SCORE_EDITOR));
        assert!(!state.loaded_assets().contains(&"bravura-font"));
        assert!(!state.loaded_assets().contains(&"score-layout"));
        // 音声編集は DAW で使える。
        assert!(state.audio_state().is_some());
    }

    #[test]
    fn switching_profiles_is_manifest_driven() {
        let mut state = ShellState::new(ProfileId::Daw).unwrap();
        state.activate_profile(ProfileId::Score).unwrap();
        assert!(state.host().is_initialized(SCORE_EDITOR));
        assert!(state.loaded_assets().contains(&"bravura-font"));
        // Score プロファイルに音声編集コンテナは含まれない（破棄され、UIにも出ない）。
        assert!(!state.host().is_initialized(AUDIO_EDITOR));
        assert!(state.audio_state().is_none());

        state.activate_profile(ProfileId::Retro).unwrap();
        assert!(!state.host().is_initialized(SCORE_EDITOR));
        assert!(!state.loaded_assets().contains(&"bravura-font"));
        assert!(state.loaded_assets().contains(&"retro-palette"));

        state.activate_profile(ProfileId::Daw).unwrap();
        assert!(!state.host().is_initialized(RETRO_EDITOR));
    }

    #[test]
    fn command_routing_and_shortcuts() {
        let mut state = ShellState::new(ProfileId::Daw).unwrap();
        assert_eq!(state.shortcut_for("audio.undo"), Some("ctrl+z"));
        assert_eq!(state.shortcut_for("transport.play"), Some("space"));

        state.execute_command("transport.play").unwrap();
        assert!(state.host().transport().playing);
        state.execute_command("transport.stop").unwrap();
        assert!(!state.host().transport().playing);

        let before = state
            .audio_state()
            .unwrap()
            .selected_region_params()
            .unwrap();
        state.execute_command("audio.trim_end").unwrap();
        let after = state
            .audio_state()
            .unwrap()
            .selected_region_params()
            .unwrap();
        assert!(after.length_samples < before.length_samples);
        state.execute_command("audio.undo").unwrap();
        assert_eq!(
            state
                .audio_state()
                .unwrap()
                .selected_region_params()
                .unwrap()
                .length_samples,
            before.length_samples
        );
        state.execute_command("audio.apply_fade").unwrap();
        assert!(
            state
                .audio_state()
                .unwrap()
                .selected_region_params()
                .unwrap()
                .fade_in_samples
                > 0
        );

        assert!(state.execute_command("no.such.command").is_err());
        // DAW では譜面コマンドのコンテナが無く実行できない。
        assert!(state.execute_command("score.open").is_err());
    }

    #[test]
    fn daw_extension_container_initializes_and_routes_commands() {
        let mut state = ShellState::new(ProfileId::Daw).unwrap();
        assert!(state.host().is_initialized(DAW_EDITOR));
        assert_eq!(state.shortcut_for("daw.undo"), Some("ctrl+z"));
        state.execute_command("daw.add_note").unwrap();
        assert_eq!(state.daw_state().unwrap().notes().len(), 1);
        state.execute_command("daw.delete_note").unwrap();
        assert_eq!(state.daw_state().unwrap().notes().len(), 0);
        state.execute_command("daw.undo").unwrap();
        assert_eq!(state.daw_state().unwrap().notes().len(), 1);
        state.execute_command("daw.toggle_bit_reduction").unwrap();
        assert!(state.daw_state().unwrap().bit_reduction().is_some());
        state.execute_command("daw.toggle_bit_reduction").unwrap();
        assert!(state.daw_state().unwrap().bit_reduction().is_none());
        state.execute_command("daw.insert_plugin").unwrap();
        assert_eq!(state.daw_state().unwrap().plugin_chain().len(), 1);
        let saved = state.execute_command("daw.save_plugin_state").unwrap();
        assert!(saved.contains('1'));
        let recovered = state.execute_command("daw.recover_plugin").unwrap();
        assert!(recovered.contains('0'));
    }

    #[test]
    fn realtime_null_output_advances_audio_transport() {
        let mut state = ShellState::new(ProfileId::Daw).unwrap();
        state.attach_audio_output(RealTimeOutput::new_null());
        state.execute_command("transport.play").unwrap();
        let start = std::time::Instant::now();
        loop {
            state.tick_preview(0).unwrap();
            if state.host().transport().position.get() > 0 {
                break;
            }
            assert!(
                start.elapsed() < std::time::Duration::from_secs(5),
                "realtime position did not advance"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(state.host().transport().playing);
        state.execute_command("transport.stop").unwrap();
        assert!(!state.host().transport().playing);
        assert!(state.detach_audio_output().is_some());
    }

    #[test]
    fn realtime_null_output_advances_score_cursor_and_seek() {
        use kss_score_model::{NoteType, Step};
        let mut state = ShellState::new(ProfileId::Score).unwrap();
        state.attach_audio_output(RealTimeOutput::new_null());
        state.execute_command("score.new").unwrap();
        let score = state.score_state_mut().unwrap();
        score.set_input_duration(NoteType::Quarter, 0);
        score.insert_pitch(Step::C, 4, None).unwrap();
        state.execute_command("transport.play").unwrap();
        let start = std::time::Instant::now();
        loop {
            state.tick_preview(0).unwrap();
            if state.host().transport().position.get() > 0 {
                break;
            }
            assert!(
                start.elapsed() < std::time::Duration::from_secs(5),
                "score realtime position did not advance"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            state
                .score_state()
                .map(|s| s.playback_sample().get() > 0)
                .unwrap_or(false)
        );
        state.seek_playback(SamplePos(12_000)).unwrap();
        let start = std::time::Instant::now();
        loop {
            state.tick_preview(0).unwrap();
            if state.host().transport().position.get() >= 12_000 {
                break;
            }
            assert!(
                start.elapsed() < std::time::Duration::from_secs(5),
                "score seek did not sync"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        state.execute_command("transport.stop").unwrap();
        assert!(!state.host().transport().playing);
        assert!(state.detach_audio_output().is_some());
    }

    #[test]
    fn tick_preview_advances_transport() {
        let mut state = ShellState::new(ProfileId::Daw).unwrap();
        state.execute_command("transport.play").unwrap();
        let n = state.tick_preview(4_800).unwrap();
        assert_eq!(n, 9_600);
        assert_eq!(state.host().transport().position.get(), 4_800);
    }
}
