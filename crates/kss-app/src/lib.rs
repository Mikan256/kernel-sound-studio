//! Kernel Sound Studio アプリシェルのヘッドレス状態。
//!
//! GPUI を開かずにテストできる部分: プロファイル管理（マニフェスト駆動）、
//! コンテナの遅延初期化、コマンド／ショートカットのルーティング、
//! 共有選択・トランスポートの同期。GPUI の描画は [`ui`] モジュールが担う。

pub mod ui;

use std::fmt;

use kss_audio_editor::{AudioEditorContainer, AudioEditorState};
use kss_container_api::{
    AUDIO_EDITOR, ContainerHost, ContainerId, DAW_EDITOR, ProfileId, RETRO_EDITOR,
    RETRO_EDITOR_MANIFEST, SCORE_EDITOR, Selection, StubContainer, ThemeRef, TransportSnapshot,
};
use kss_container_daw::{BitReductionParams, DawContainer, DawState, builtin_descriptor};
use kss_container_score::{ScoreEditorContainer, ScoreEditorState};
use kss_core::TickPos;

/// シェル状態の結果型（表示用文字列エラー）。
pub type Result<T> = std::result::Result<T, String>;

/// アプリシェルの状態（プロファイル＋ホスト）。
#[derive(Debug)]
pub struct ShellState {
    host: ContainerHost,
    daw_saved_plugin_states: usize,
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
        host.register_with_id(RETRO_EDITOR, || StubContainer::new(&RETRO_EDITOR_MANIFEST));
        Self {
            host,
            daw_saved_plugin_states: 0,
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

    fn daw_state_mut(&mut self) -> Option<&mut DawState> {
        self.host
            .get_as::<DawContainer>(DAW_EDITOR)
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

    /// コマンドを実行する（コマンドバス）。
    ///
    /// 対応するコンテナが現在のプロファイルで初期化済みの場合にだけ
    /// 実効し、結果のラベル文字列を返す。
    pub fn execute_command(&mut self, command_id: &str) -> Result<String> {
        match command_id {
            "transport.play" => {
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
            "retro.open" => {
                if self.host.is_initialized(RETRO_EDITOR) {
                    Ok("retro-editor を開く（後続タスクで実装）".into())
                } else {
                    Err("container retro-editor is not initialized".into())
                }
            }
            _ => Err(format!("unknown command: {command_id}")),
        }
    }

    /// プレビューを `frames` フレーム進める（再生ポンプ／スモーク用）。
    /// リージョン終端へ達したら自動停止する。処理したサンプル数を返す。
    pub fn tick_preview(&mut self, frames: usize) -> Result<usize> {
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
    fn tick_preview_advances_transport() {
        let mut state = ShellState::new(ProfileId::Daw).unwrap();
        state.execute_command("transport.play").unwrap();
        let n = state.tick_preview(4_800).unwrap();
        assert_eq!(n, 9_600);
        assert_eq!(state.host().transport().position.get(), 4_800);
    }
}
