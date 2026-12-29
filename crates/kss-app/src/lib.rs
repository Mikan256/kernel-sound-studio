//! Kernel Sound Studio アプリシェルのヘッドレス状態。
//!
//! GPUI を開かずにテストできる部分: プロファイル管理（マニフェスト駆動）、
//! コンテナの遅延初期化、コマンド／ショートカットのルーティング、
//! 共有選択・トランスポートの同期。GPUI の描画は [`ui`] モジュールが担う。

pub mod keyboard;
pub mod mad_ui;
pub mod preset;
pub mod project;
pub mod ui;

pub use keyboard::{KeyRect, KeyboardKey, ScreenKeyboard, layout_keyboard, note_name};

use std::fmt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use kss_audio_editor::{AudioEditorContainer, AudioEditorState};
use kss_audio_output::{
    BlockSource, LiveHandle, MidiInputSession, OutputKind, OutputSnapshot, RealTimeOutput,
    schedule_pattern_events, try_start_midi_input as try_start_external_midi_input,
};
use kss_container_api::{
    AUDIO_EDITOR, ContainerHost, ContainerId, DAW_EDITOR, ProfileId, SCORE_EDITOR, Selection,
    ThemeRef, TransportSnapshot,
};
use kss_container_daw::{
    BitReducer, BitReductionParams, DawContainer, DawState, FrameRange, MadPeak, MadSlice,
    MadSliceUpdate, MadState, MadStepUpdate, PluginDescriptor, PluginFormat, PluginId,
    PluginParameterInfo, PluginProgramsInfo, SilenceDetectParams, SliceId, builtin_descriptor,
};
use kss_container_score::{ScoreEditorContainer, ScoreEditorState};
use kss_core::hash::{base64_decode, base64_encode};
use kss_core::{MediaId, SamplePos, TickPos};
use kss_engine::Playback;

/// シェル状態の結果型（表示用文字列エラー）。
pub type Result<T> = std::result::Result<T, String>;

/// 実時間出力に接続中の音源の種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputSourceKind {
    Audio,
    Daw,
    Score,
    Mad,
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

/// オフライン合成済みバッファ（音MAD 試聴等）を実時間出力へ流す音源。
struct BufferBlockSource {
    samples: Vec<f32>,
    sample_rate: u32,
    channels: u16,
    position: i64,
    playing: bool,
    loop_range: Option<(SamplePos, SamplePos)>,
}

impl BufferBlockSource {
    fn new(buffer: kss_engine::AudioBuffer) -> Self {
        let channels = buffer.channels().max(1);
        Self {
            samples: buffer.samples().to_vec(),
            sample_rate: buffer.sample_rate().max(1),
            channels,
            position: 0,
            playing: false,
            loop_range: None,
        }
    }

    fn total_frames(&self) -> i64 {
        let ch = self.channels.max(1) as usize;
        (self.samples.len() / ch) as i64
    }
}

impl BlockSource for BufferBlockSource {
    fn process_block(&mut self, out: &mut [f32], frames: usize) -> std::result::Result<(), String> {
        let ch = self.channels.max(1) as usize;
        let needed = frames.saturating_mul(ch);
        if out.len() < needed {
            return Err(format!(
                "output buffer too small: need {needed}, got {}",
                out.len()
            ));
        }
        out[..needed].fill(0.0);
        if !self.playing {
            return Ok(());
        }
        let total = self.total_frames();
        if total <= 0 {
            return Ok(());
        }
        for frame in 0..frames {
            if let Some((start, end)) = self.loop_range {
                let loop_start = start.get().clamp(0, total);
                let loop_end = end.get().clamp(loop_start, total);
                if loop_end > loop_start && self.position >= loop_end {
                    self.position = loop_start;
                }
            }
            if self.position < 0 || self.position >= total {
                continue;
            }
            let src = self.position as usize * ch;
            let dst = frame * ch;
            out[dst..dst + ch].copy_from_slice(&self.samples[src..src + ch]);
            self.position += 1;
        }
        Ok(())
    }

    fn position(&self) -> SamplePos {
        SamplePos(self.position)
    }

    fn is_playing(&self) -> bool {
        self.playing
    }

    fn play(&mut self) {
        self.playing = true;
    }

    fn stop(&mut self) {
        self.playing = false;
    }

    fn seek(&mut self, position: SamplePos) {
        self.position = position.get();
    }

    fn set_loop(
        &mut self,
        range: Option<(SamplePos, SamplePos)>,
    ) -> std::result::Result<(), String> {
        if let Some((start, end)) = range
            && end <= start
        {
            return Err(format!(
                "loop end {} must be greater than start {}",
                end.get(),
                start.get()
            ));
        }
        self.loop_range = range;
        Ok(())
    }

    fn loop_range(&self) -> Option<(SamplePos, SamplePos)> {
        self.loop_range
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn channels(&self) -> u16 {
        self.channels
    }

    fn total_samples(&self) -> i64 {
        self.total_frames()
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
    /// 画面鍵盤の押下状態。
    keyboard: ScreenKeyboard,
    /// ライブ試聴ハンドル（出力接続時のみ有効）。
    live_handle: Option<LiveHandle>,
    /// ライブバス音量（dB。音源差し替え時にも再適用する）。
    live_gain_db: f64,
    /// 外部 MIDI 入力セッション（接続時のみ）。
    midi_session: Option<MidiInputSession>,
    /// 外部 MIDI 入力の状態ラベル（起動継続のための表示用）。
    midi_status: String,
    /// 現在のプロジェクトの保存先（未保存なら `None`）。
    project_path: Option<PathBuf>,
    /// 最後にプロジェクトへ保存/読込した時点の内容指紋。`None` は未保存扱い
    /// （自動保存からの復旧直後など）。
    saved_fingerprint: Option<String>,
    /// 自動保存ファイルのパス（未設定なら自動保存しない）。
    autosave_path: Option<PathBuf>,
    /// 自動保存の間隔（編集検知後の猶予）。
    autosave_interval: Duration,
    /// 直近の自動保存時刻。
    last_autosave_at: Option<Instant>,
    /// 未保存の編集を初めて検知した時刻（自動保存の起算点）。
    dirty_since: Option<Instant>,
    /// `note_edit` 等で検知した未保存ヒント（表示用。権威判定は指紋比較）。
    edit_hint_dirty: bool,
    /// 未保存確認（終了ダイアログ）を表示中か。
    exit_confirmation_pending: bool,
    /// 未保存確認を経て強制終了が確定したか（ウィンドウ終了許可用）。
    force_exit: bool,
    /// VST3 プラグインのパス入力（UI から設定、`daw.insert_vst3_plugin` が参照）。
    vst3_plugin_path: String,
    /// 現在開いている VST3 エディタ（PluginId, X11 window id）。
    open_editors: Vec<(PluginId, u64)>,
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
        Self {
            host,
            daw_saved_plugin_states: 0,
            output: None,
            output_source: None,
            last_output_position: 0,
            keyboard: ScreenKeyboard::new(),
            live_handle: None,
            live_gain_db: 0.0,
            midi_session: None,
            midi_status: "midi: not started".to_string(),
            project_path: None,
            saved_fingerprint: None,
            autosave_path: None,
            autosave_interval: project::DEFAULT_AUTOSAVE_INTERVAL,
            last_autosave_at: None,
            dirty_since: None,
            edit_hint_dirty: false,
            exit_confirmation_pending: false,
            force_exit: false,
            vst3_plugin_path: std::env::var("KSS_VST3_PLUGIN").unwrap_or_default(),
            open_editors: Vec::new(),
        }
    }

    /// 指定プロファイルを有効化し、そのコンテナだけを初期化して起動する。
    pub fn new(profile: ProfileId) -> Result<Self> {
        let mut state = Self::without_profile();
        state.activate_profile(profile.canonical())?;
        // 開発・撮影用の明示オプトイン: KSS_VST3_AUTOLOAD=1 かつ KSS_VST3_PLUGIN があれば
        // 起動直後に統合 DAW へ実 VST3 をロードする（既定では手動操作のみ）。
        if std::env::var("KSS_VST3_AUTOLOAD").as_deref() == Ok("1") && state.daw_state().is_some() {
            let _ = state.execute_command("daw.insert_vst3_plugin");
        }
        Ok(state)
    }

    /// GUI の DAW 初期表示用: タイムラインが空ならデモ音源（2 秒の基準トーン）を
    /// 1 リージョンとして追加し、波形が見える初期状態を作る。
    ///
    /// ヘッドレスの `ShellState::new`／スモーク／テストは呼ばないため、
    /// 既存のトラック数・リージョン数・ミックス期待値を変えない。
    /// 追加後は保存済み基準指紋を更新し、起動直後を「保存済み」にする。
    pub fn seed_daw_demo_timeline(&mut self) -> Result<()> {
        if self.profile() != Some(ProfileId::Daw) {
            return Ok(());
        }
        let has_regions = self
            .daw_state()
            .is_some_and(|d| !d.timeline_regions().is_empty());
        if has_regions {
            return Ok(());
        }
        let buffer = kss_engine::reference_tone(48_000, 2, 48_000, 330.0)
            .map_err(|e| format!("demo tone generation failed: {e}"))?;
        let bytes = kss_engine::encode_wav_pcm16(&buffer);
        let daw = self
            .daw_state_mut()
            .ok_or_else(|| "DAW container not initialized".to_string())?;
        daw.import_wav_new_track("Demo Tone.wav", bytes, SamplePos::ZERO)?;
        self.saved_fingerprint = Some(self.content_fingerprint());
        Ok(())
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
        self.close_all_editors();
        if let Some(out) = &self.output {
            out.stop();
            out.clear_source();
        }
        self.output_source = None;
        self.last_output_position = 0;
        let _ = self.keyboard.release_all();
        if let Some(handle) = &self.live_handle {
            handle.all_notes_off(0);
        }
        self.host
            .activate_profile(profile)
            .map_err(|e| e.to_string())?;
        self.host
            .ensure_profile_containers()
            .map_err(|e| e.to_string())?;
        self.daw_saved_plugin_states = 0;
        self.sync_from_audio();
        // プロファイル切替で作り直した初期状態を「保存済み」基準にする
        // （従来どおり切替自体は未保存確認の対象にしない）。
        self.project_path = None;
        self.saved_fingerprint = Some(self.content_fingerprint());
        self.dirty_since = None;
        self.last_autosave_at = None;
        self.edit_hint_dirty = false;
        self.exit_confirmation_pending = false;
        self.force_exit = false;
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

    /// VST3 パス入力欄の現在値。
    pub fn vst3_plugin_path(&self) -> &str {
        &self.vst3_plugin_path
    }

    /// VST3 パス入力欄を更新する（空欄も許容し、ロード時に検証）。
    pub fn set_vst3_plugin_path(&mut self, path: impl Into<String>) {
        self.vst3_plugin_path = path.into();
    }

    /// 入力済み（または引数）の VST3 バンドル/モジュールを統合 DAW にロードする。
    ///
    /// `daw.insert_vst3_plugin` コマンドと同じ処理。パス未入力・存在しない・worker 不在・
    /// プラグインロード失敗は明確なエラーを返し、既存のチェーンと編集を壊さない。
    pub fn insert_vst3_plugin(&mut self, explicit_path: Option<&str>) -> Result<String> {
        let raw = explicit_path
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| self.vst3_plugin_path.trim().to_string());
        if raw.is_empty() {
            return Err("VST3 バンドル/モジュールのパスが空です。例: /path/to/plugin.vst3".into());
        }
        let raw_path = PathBuf::from(&raw);
        if !raw_path.exists() {
            return Err(format!("VST3 パスが見つかりません: {raw}"));
        }
        let canonical = std::fs::canonicalize(&raw_path).unwrap_or(raw_path);
        let name_hint = canonical
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "vst3-plugin".into());
        let descriptor = PluginDescriptor::vst3_bundle(&canonical, name_hint)
            .map_err(|e| format!("VST3 ディスクリプタを作成できません: {e}"))?;
        let plugin_name = descriptor.name.clone();
        let id = {
            let daw = self
                .daw_state_mut()
                .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
            daw.load_plugin(&descriptor)
                .map_err(|e| format!("VST3 プラグインをロードできませんでした: {e}"))?
        };
        self.vst3_plugin_path = canonical.to_string_lossy().into_owned();
        self.note_edit(Instant::now());
        self.refresh_output_source();
        Ok(format!(
            "VST3 プラグインを挿入しました: {plugin_name} [vst3] ({id})"
        ))
    }

    /// チェーン末尾のプラグインへパラメータを設定する（主に VST3 パラメータ操作用）。
    pub fn set_last_plugin_parameter(&mut self, key: &str, value: f64) -> Result<String> {
        let key = key.trim();
        if key.is_empty() {
            return Err("パラメータキーが空です（例: 0）".into());
        }
        if !value.is_finite() {
            return Err("パラメータ値は有限の数値で指定してください（例: 0.5）".into());
        }
        let (id, name) = {
            let daw = self
                .daw_state_mut()
                .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
            let id = daw
                .plugin_chain()
                .last()
                .copied()
                .ok_or_else(|| "プラグインチェーンが空です".to_string())?;
            daw.set_plugin_parameter(id, key, value)
                .map_err(|e| format!("パラメータ {key} を設定できませんでした: {e}"))?;
            let name = daw
                .plugin_host()
                .descriptor(id)
                .map(|d| d.name.clone())
                .unwrap_or_else(|| id.to_string());
            (id, name)
        };
        self.note_edit(Instant::now());
        Ok(format!(
            "パラメータ設定: {name} ({id}) key={key} value={value:.3}"
        ))
    }

    /// チェーン末尾のプラグインを外す。
    pub fn remove_last_plugin(&mut self) -> Result<String> {
        let removed = {
            let daw = self
                .daw_state_mut()
                .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
            daw.remove_last_plugin()
        };
        let removed =
            removed.ok_or_else(|| "チェーンに削除できるプラグインがありません".to_string())?;
        self.note_edit(Instant::now());
        self.refresh_output_source();
        Ok(format!("プラグインを削除しました: {removed}"))
    }

    /// 最後のプラグインのパラメータ一覧を取得する（VST3 introspection）。
    pub fn plugin_parameter_list(&mut self, id: PluginId) -> Result<Vec<PluginParameterInfo>> {
        let daw = self
            .daw_state_mut()
            .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
        daw.plugin_host_mut()
            .list_parameters(id)
            .map_err(|e| format!("パラメータ一覧を取得できませんでした: {e}"))
    }

    /// パラメータの表示文字列を取得する。
    pub fn plugin_parameter_string(&mut self, id: PluginId, param_id: u32) -> Result<String> {
        let daw = self
            .daw_state_mut()
            .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
        daw.plugin_host_mut()
            .parameter_string(id, param_id)
            .map_err(|e| format!("パラメータ表示文字列を取得できませんでした: {e}"))
    }

    /// 正規化値（0.0..=1.0）を指定パラメータへ適用する。
    pub fn set_plugin_parameter_by_id(
        &mut self,
        id: PluginId,
        param_id: u32,
        value: f64,
    ) -> Result<String> {
        if !value.is_finite() || !(0.0..=1.0).contains(&value) {
            return Err("パラメータ値は 0.0〜1.0 の範囲で指定してください".into());
        }
        let key = param_id.to_string();
        let display = {
            let daw = self
                .daw_state_mut()
                .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
            daw.plugin_host_mut()
                .set_parameter(id, &key, value)
                .map_err(|e| format!("パラメータ {param_id} を設定できませんでした: {e}"))?;
            daw.plugin_host_mut()
                .parameter_string(id, param_id)
                .unwrap_or_default()
        };
        self.note_edit(Instant::now());
        Ok(format!(
            "パラメータ {param_id} = {value:.3}{}",
            if display.is_empty() {
                String::new()
            } else {
                format!("（{display}）")
            }
        ))
    }

    /// 最後のプラグインへ VST3 バイパスを設定する。
    pub fn set_last_plugin_bypass(&mut self, bypass: bool) -> Result<String> {
        let id = {
            let daw = self
                .daw_state_mut()
                .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
            let id = daw
                .plugin_chain()
                .last()
                .copied()
                .ok_or_else(|| "プラグインチェーンが空です".to_string())?;
            daw.plugin_host_mut()
                .set_bypass(id, bypass)
                .map_err(|e| format!("バイパスを設定できませんでした: {e}"))?;
            id
        };
        self.note_edit(Instant::now());
        Ok(format!(
            "バイパス {}: {id}",
            if bypass { "ON" } else { "OFF" }
        ))
    }

    /// プラグインのユニット／プログラムリスト一覧を取得する。
    pub fn plugin_program_list(&mut self, id: PluginId) -> Result<PluginProgramsInfo> {
        let daw = self
            .daw_state_mut()
            .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
        daw.plugin_host_mut()
            .list_programs(id)
            .map_err(|e| format!("プログラム一覧を取得できませんでした: {e}"))
    }

    /// プログラムリストから 1 プログラムを選択する。
    pub fn select_plugin_program(
        &mut self,
        id: PluginId,
        list_id: i32,
        program_index: i32,
    ) -> Result<String> {
        {
            let daw = self
                .daw_state_mut()
                .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
            daw.plugin_host_mut()
                .select_program(id, list_id, program_index)
                .map_err(|e| format!("プログラムを選択できませんでした: {e}"))?;
        }
        self.note_edit(Instant::now());
        self.refresh_output_source_forced();
        Ok(format!(
            "プログラム読込: list={list_id} index={program_index}"
        ))
    }

    /// 最後のプラグインの現在状態へ名前を付けてユーザープリセットに保存する。
    pub fn save_current_preset(&mut self, name: &str) -> Result<String> {
        let dir = crate::preset::preset_dir();
        self.save_current_preset_in(&dir, name)
    }

    /// 明示ディレクトリへユーザープリセットを保存する（テスト・上書き用）。
    pub fn save_current_preset_in(&mut self, dir: &std::path::Path, name: &str) -> Result<String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("プリセット名が空です".into());
        }
        let (id, descriptor) = {
            let daw = self
                .daw_state()
                .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
            let id = daw
                .plugin_chain()
                .last()
                .copied()
                .ok_or_else(|| "プラグインチェーンが空です".to_string())?;
            let descriptor = daw
                .plugin_host()
                .descriptor(id)
                .cloned()
                .ok_or_else(|| "プラグインディスクリプタが見つかりません".to_string())?;
            (id, descriptor)
        };
        let state = {
            let daw = self
                .daw_state_mut()
                .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
            daw.save_plugin_state(id)
                .map_err(|e| format!("プラグイン状態を取得できませんでした: {e}"))?
        };
        let format = match descriptor.format {
            PluginFormat::Vst3 => "vst3",
            PluginFormat::Clap => "clap",
        };
        let preset = crate::preset::PluginPreset {
            name: name.to_string(),
            plugin_id: descriptor.id.clone(),
            plugin_name: descriptor.name.clone(),
            format: format.to_string(),
            state_base64: base64_encode(&state),
            created_at: crate::preset::now_timestamp(),
        };
        crate::preset::save_preset_in(dir, &preset)?;
        Ok(format!(
            "プリセットを保存しました: {name}（{} / {} bytes）",
            descriptor.name,
            state.len()
        ))
    }

    /// 最後のプラグインへ名前付きユーザープリセットを適用する。
    pub fn load_plugin_preset(&mut self, name: &str) -> Result<String> {
        let dir = crate::preset::preset_dir();
        self.load_plugin_preset_in(&dir, name)
    }

    /// 明示ディレクトリからユーザープリセットを適用する。
    pub fn load_plugin_preset_in(&mut self, dir: &std::path::Path, name: &str) -> Result<String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("読込むプリセット名が空です".into());
        }
        let (id, descriptor) = {
            let daw = self
                .daw_state()
                .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
            let id = daw
                .plugin_chain()
                .last()
                .copied()
                .ok_or_else(|| "プラグインチェーンが空です".to_string())?;
            let descriptor = daw
                .plugin_host()
                .descriptor(id)
                .cloned()
                .ok_or_else(|| "プラグインディスクリプタが見つかりません".to_string())?;
            (id, descriptor)
        };
        let presets = crate::preset::list_presets_in(dir)?;
        let preset = presets
            .iter()
            .find(|p| p.plugin_id == descriptor.id && p.name == name)
            .ok_or_else(|| {
                format!(
                    "プリセットが見つかりません: {name}（対象プラグイン: {}）",
                    descriptor.name
                )
            })?;
        let bytes = base64_decode(&preset.state_base64)
            .map_err(|e| format!("プリセットの状態データが破損しています: {e}"))?;
        {
            let daw = self
                .daw_state_mut()
                .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
            daw.load_plugin_state(id, &bytes)
                .map_err(|e| format!("プリセット状態を適用できませんでした: {e}"))?;
        }
        self.note_edit(Instant::now());
        self.refresh_output_source_forced();
        Ok(format!(
            "プリセットを適用しました: {name}（{} / {} bytes）",
            descriptor.name,
            bytes.len()
        ))
    }

    /// 最後のプラグインの名前付きユーザープリセットを削除する。
    pub fn delete_plugin_preset(&mut self, name: &str) -> Result<String> {
        let dir = crate::preset::preset_dir();
        self.delete_plugin_preset_in(&dir, name)
    }

    /// 明示ディレクトリからユーザープリセットを削除する。
    pub fn delete_plugin_preset_in(&mut self, dir: &std::path::Path, name: &str) -> Result<String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("削除するプリセット名が空です".into());
        }
        let descriptor = {
            let daw = self
                .daw_state()
                .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
            let id = daw
                .plugin_chain()
                .last()
                .copied()
                .ok_or_else(|| "プラグインチェーンが空です".to_string())?;
            daw.plugin_host()
                .descriptor(id)
                .cloned()
                .ok_or_else(|| "プラグインディスクリプタが見つかりません".to_string())?
        };
        let removed = crate::preset::delete_preset_in(dir, &descriptor.id, name)?;
        if !removed {
            return Err(format!(
                "プリセットが見つかりません: {name}（対象プラグイン: {}）",
                descriptor.name
            ));
        }
        Ok(format!("プリセットを削除しました: {name}"))
    }

    /// VST3 エディタを開き、X11 ウィンドウ ID を返す（X11/XWayland 必須）。
    pub fn open_plugin_editor(&mut self, id: PluginId) -> Result<u64> {
        let display = std::env::var("DISPLAY").ok();
        self.open_plugin_editor_with_display(id, display.as_deref())
    }

    /// DISPLAY を明示して VST3 エディタを開く（ヘッドレステスト用にも使う）。
    pub fn open_plugin_editor_with_display(
        &mut self,
        id: PluginId,
        display: Option<&str>,
    ) -> Result<u64> {
        if display.unwrap_or("").trim().is_empty() {
            return Err(
                "VST3 エディタを開けません: DISPLAY が未設定です（X11/XWayland が必要です。Wayland ネイティブは未対応）"
                    .into(),
            );
        }
        let window = {
            let daw = self
                .daw_state_mut()
                .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
            daw.plugin_host_mut()
                .open_editor(id)
                .map_err(|e| format!("プラグインエディタを開けませんでした: {e}"))?
        };
        if let Some(existing) = self
            .open_editors
            .iter_mut()
            .find(|(editor_id, _)| *editor_id == id)
        {
            existing.1 = window;
        } else {
            self.open_editors.push((id, window));
        }
        Ok(window)
    }

    /// 開いている VST3 エディタを閉じる。
    pub fn close_plugin_editor(&mut self, id: PluginId) -> Result<()> {
        let was_open = self
            .open_editors
            .iter()
            .any(|(editor_id, _)| *editor_id == id);
        if !was_open {
            return Err("このプラグインのエディタは開いていません".into());
        }
        {
            let daw = self
                .daw_state_mut()
                .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
            daw.plugin_host_mut()
                .close_editor(id)
                .map_err(|e| format!("プラグインエディタを閉じられませんでした: {e}"))?;
        }
        self.open_editors.retain(|(editor_id, _)| *editor_id != id);
        Ok(())
    }

    /// 指定プラグインのエディタが開いていれば X11 ウィンドウ ID を返す。
    pub fn editor_window(&self, id: PluginId) -> Option<u64> {
        self.open_editors
            .iter()
            .find(|(editor_id, _)| *editor_id == id)
            .map(|(_, window)| *window)
    }

    /// 開いている全 VST3 エディタを閉じる（プロファイル切替・終了時）。
    pub fn close_all_editors(&mut self) {
        if self.open_editors.is_empty() {
            return;
        }
        let editors: Vec<(PluginId, u64)> = std::mem::take(&mut self.open_editors);
        if let Some(daw) = self.daw_state_mut() {
            for (id, _) in editors {
                let _ = daw.plugin_host_mut().close_editor(id);
            }
        }
    }

    /// Retro 互換アクセサ（T37: 単一の DAW 状態を返す）。
    pub fn retro_state(&self) -> Option<&DawState> {
        self.daw_state()
    }

    /// Retro 互換アクセサ（T37: 単一の DAW 状態への可変参照）。
    pub fn retro_state_mut(&mut self) -> Option<&mut DawState> {
        self.daw_state_mut()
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
        let handle = output.live_handle();
        if self.live_gain_db != 0.0 {
            let _ = handle.set_master_gain_db(self.live_gain_db);
        }
        self.output = Some(output);
        self.live_handle = Some(handle);
    }

    /// 実時間オーディオ出力を外して返す（再生は停止する）。
    pub fn detach_audio_output(&mut self) -> Option<RealTimeOutput> {
        if let Some(out) = &self.output {
            out.stop();
            out.clear_source();
        }
        self.output_source = None;
        self.last_output_position = 0;
        self.midi_session = None;
        self.live_handle = None;
        let _ = self.keyboard.release_all();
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
        let daw_has_audio = self
            .daw_state()
            .map(|d| {
                d.document().regions().any(|r| {
                    d.document()
                        .clip(r.clip_id())
                        .is_some_and(|c| matches!(c.kind(), kss_core::ClipKind::Audio { .. }))
                })
            })
            .unwrap_or(false);
        let daw_has_notes = self
            .daw_state()
            .map(|d| !d.notes().is_empty())
            .unwrap_or(false)
            || daw_has_audio;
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
        // ライブ試聴（画面鍵盤・外部 MIDI）を重ねる。
        // 試聴シンセは簡易音源であり、SFZ の完全リアルタイム発音（T19）までの
        // 即時試聴経路として扱う（既存の SFZ オフライン経路は不変）。
        let source = match &self.output {
            Some(out) => {
                let handle = out.live_handle();
                if self.live_gain_db != 0.0 {
                    let _ = handle.set_master_gain_db(self.live_gain_db);
                }
                handle.wrap_source(source)
            }
            None => source,
        };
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
        // 音MAD 試聴は専用バッファ音源。通常の編集リフレッシュで差し替えない。
        if self.output_source == Some(OutputSourceKind::Mad) {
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
            Some(OutputSourceKind::Score) => self
                .score_state()
                .map(|s| s.playback_dirty())
                .unwrap_or(false),
            Some(OutputSourceKind::Mad) | None => false,
        };
        if dirty {
            let _ = self.push_output_source(false);
        }
    }

    /// コマンド経由の編集後に音源を差し替える。
    fn refresh_output_source_forced(&mut self) {
        if self.output_source == Some(OutputSourceKind::Mad) {
            return;
        }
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
        self.note_edit(Instant::now());
        self.refresh_output_source_forced();
        Ok(format!("DAW SFZ 音源: {}", path.display()))
    }

    /// DAW の SFZ 音源設定を解除する。
    pub fn clear_daw_sfz(&mut self) -> Result<String> {
        let state = self
            .daw_state_mut()
            .ok_or_else(|| "DAW コンテナが初期化されていません".to_string())?;
        state.clear_sfz_path();
        self.note_edit(Instant::now());
        self.refresh_output_source_forced();
        Ok("DAW SFZ 音源を解除しました".into())
    }

    /// Retro の SFZ 音源ファイルを設定する（未指定・不在は明示エラー）。
    pub fn set_retro_sfz_file(&mut self, path: &std::path::Path) -> Result<String> {
        let state = self
            .retro_state_mut()
            .ok_or_else(|| "Retro コンテナが初期化されていません".to_string())?;
        state.set_sfz_path(path)?;
        self.note_edit(Instant::now());
        self.refresh_output_source_forced();
        Ok(format!("Retro SFZ 音源: {}", path.display()))
    }

    /// Retro パターンの指定ステップを反転し、選択ステップにする。
    pub fn retro_pattern_toggle(&mut self, index: usize) -> Result<String> {
        let state = self
            .retro_state_mut()
            .ok_or_else(|| "Retro コンテナが初期化されていません".to_string())?;
        let on = state.pattern_toggle(index)?;
        state.set_pattern_selected_step(index)?;
        self.note_edit(Instant::now());
        Ok(format!(
            "パターン ステップ {} {}",
            index + 1,
            if on { "ON" } else { "OFF" }
        ))
    }

    /// 選択中パターンステップのノート番号を増減する（Undo 対象）。
    pub fn retro_pattern_nudge_note(&mut self, delta: i16) -> Result<String> {
        let state = self
            .retro_state_mut()
            .ok_or_else(|| "Retro コンテナが初期化されていません".to_string())?;
        let index = state.pattern_selected_step();
        let current = state
            .pattern()
            .step(index)
            .ok_or_else(|| format!("pattern step {index} not found"))?
            .note as i16;
        let next = (current + delta).clamp(0, 127) as u8;
        state.pattern_set_note(index, next)?;
        self.note_edit(Instant::now());
        Ok(format!("パターン ステップ {} ノート {}", index + 1, next))
    }

    /// 選択中パターンステップのベロシティを増減する（Undo 対象）。
    pub fn retro_pattern_nudge_velocity(&mut self, delta: i16) -> Result<String> {
        let state = self
            .retro_state_mut()
            .ok_or_else(|| "Retro コンテナが初期化されていません".to_string())?;
        let index = state.pattern_selected_step();
        let current = state
            .pattern()
            .step(index)
            .ok_or_else(|| format!("pattern step {index} not found"))?
            .velocity as i16;
        let next = (current + delta).clamp(1, 127) as u8;
        state.pattern_set_velocity(index, next)?;
        self.note_edit(Instant::now());
        Ok(format!(
            "パターン ステップ {} ベロシティ {}",
            index + 1,
            next
        ))
    }

    /// Retro パターンを SFZ 音源で試聴レンダし、ライブキューへも投入する。
    ///
    /// SFZ 音そのものは CLAP ワーカー優先のオフラインレンダで検証し、
    /// ライブ試聴キューへの投入は簡易シンセ発音として行う（ADR-0009）。
    /// ライブハンドル未接続時は投入 0 件として報告する（エラーにはしない）。
    pub fn retro_pattern_preview(&mut self, loops: usize) -> Result<String> {
        let (outcome, schedule) = {
            let state = self
                .retro_state()
                .ok_or_else(|| "Retro コンテナが初期化されていません".to_string())?;
            let outcome = state.render_pattern_preview_outcome(loops)?;
            let schedule: Vec<(u32, u8, u8)> = state
                .pattern_live_schedule(loops)
                .iter()
                .map(|e| (e.offset_frames, e.note, e.velocity))
                .collect();
            (outcome, schedule)
        };
        let peak = outcome
            .buffer
            .samples()
            .iter()
            .fold(0.0f32, |a, s| a.max(s.abs()));
        let pushed = match &self.live_handle {
            Some(handle) => schedule_pattern_events(handle, &schedule),
            None => 0,
        };
        Ok(format!(
            "パターン試聴 {} ループ: {} / peak {:.6} / ライブ投入 {} 件",
            loops.max(1),
            outcome.backend.label(),
            peak,
            pushed
        ))
    }

    /// Retro の SFZ 音源設定を解除する。
    pub fn clear_retro_sfz(&mut self) -> Result<String> {
        let state = self
            .retro_state_mut()
            .ok_or_else(|| "Retro コンテナが初期化されていません".to_string())?;
        state.clear_sfz_path();
        self.note_edit(Instant::now());
        self.refresh_output_source_forced();
        Ok("Retro SFZ 音源を解除しました".into())
    }

    // ---- 音MAD（kss-mad / DawState の窓口） ----

    /// DAW 内の音MAD 状態（読み取り専用）。
    pub fn mad_state(&self) -> Option<&MadState> {
        self.daw_state().map(|d| d.mad())
    }

    /// DAW 内の音MAD 状態への可変参照。
    pub fn mad_state_mut(&mut self) -> Option<&mut MadState> {
        self.daw_state_mut().map(|d| d.mad_mut())
    }

    fn mad_missing() -> String {
        "DAW コンテナが初期化されていません".to_string()
    }

    /// MAD 編集を実行し、永続化対象の内容が実際に変わった時だけ編集通知する。
    /// 失敗時は `DawState` 側で状態・履歴が保持され、ここでも通知しない。
    fn mad_edit<T>(&mut self, edit: impl FnOnce(&mut DawState) -> Result<T>) -> Result<T> {
        let before = {
            let daw = self.daw_state().ok_or_else(Self::mad_missing)?;
            daw.mad_to_json()
        };
        let result = {
            let daw = self.daw_state_mut().ok_or_else(Self::mad_missing)?;
            edit(daw)
        };
        match result {
            Ok(value) => {
                let changed = self
                    .daw_state()
                    .is_some_and(|daw| daw.mad_to_json() != before);
                if changed {
                    self.note_edit(Instant::now());
                    self.refresh_output_source();
                }
                Ok(value)
            }
            Err(error) => Err(error),
        }
    }

    /// 音声ファイルを取り込んで非破壊 MediaStore へ登録し、全体スライスを追加する。
    pub fn mad_import_audio_file(&mut self, path: &std::path::Path) -> Result<SliceId> {
        self.mad_edit(|daw| daw.mad_import_audio_file(path))
    }

    /// 音声バイト列を取り込んで非破壊 MediaStore へ登録し、全体スライスを追加する。
    pub fn mad_import_audio_bytes(
        &mut self,
        name: &str,
        bytes: Vec<u8>,
        source_path: Option<String>,
    ) -> Result<SliceId> {
        self.mad_edit(|daw| daw.mad_import_audio_bytes(name, bytes, source_path))
    }

    /// [`Self::mad_import_audio_file`] の別名。
    pub fn import_mad_audio_file(&mut self, path: &std::path::Path) -> Result<SliceId> {
        self.mad_import_audio_file(path)
    }

    /// [`Self::mad_import_audio_bytes`] の別名。
    pub fn import_mad_audio_bytes(
        &mut self,
        name: &str,
        bytes: Vec<u8>,
        source_path: Option<String>,
    ) -> Result<SliceId> {
        self.mad_import_audio_bytes(name, bytes, source_path)
    }

    /// 選択中（無ければ単一）メディアをサイレンス自動スライスする。
    pub fn mad_auto_slice(&mut self, threshold_db: f64, min_ms: f64) -> Result<Vec<SliceId>> {
        self.mad_edit(|daw| daw.mad_auto_slice(threshold_db, min_ms))
    }

    /// [`Self::mad_auto_slice`] の別名。
    pub fn auto_slice_mad(&mut self, threshold_db: f64, min_ms: f64) -> Result<Vec<SliceId>> {
        self.mad_auto_slice(threshold_db, min_ms)
    }

    /// 指定メディアをサイレンス自動スライスする。
    pub fn mad_auto_slice_media(
        &mut self,
        media_id: MediaId,
        params: SilenceDetectParams,
    ) -> Result<Vec<SliceId>> {
        self.mad_edit(|daw| daw.auto_slice_mad_media(media_id, params))
    }

    /// 検出済み範囲をスライスとして一括追加する。
    pub fn mad_auto_slice_ranges(
        &mut self,
        media_id: MediaId,
        ranges: &[FrameRange],
    ) -> Result<Vec<SliceId>> {
        self.mad_edit(|daw| daw.auto_slice_mad_ranges(media_id, ranges))
    }

    /// スライスを追加する（Undo 対象）。
    pub fn mad_add_slice(&mut self, slice: MadSlice) -> Result<()> {
        self.mad_edit(|daw| daw.mad_add_slice(slice))
    }

    /// [`Self::mad_add_slice`] の別名。
    pub fn add_mad_slice(&mut self, slice: MadSlice) -> Result<()> {
        self.mad_add_slice(slice)
    }

    /// スライスを更新する（Undo 対象）。
    pub fn mad_update_slice(&mut self, id: &SliceId, update: MadSliceUpdate) -> Result<()> {
        self.mad_edit(|daw| daw.mad_update_slice(id, update))
    }

    /// [`Self::mad_update_slice`] の別名。
    pub fn update_mad_slice(&mut self, id: &SliceId, update: MadSliceUpdate) -> Result<()> {
        self.mad_update_slice(id, update)
    }

    /// スライスを削除し、参照するパッド・ステップを原子的に解除する（Undo 対象）。
    pub fn mad_delete_slice(&mut self, id: &SliceId) -> Result<()> {
        self.mad_edit(|daw| daw.mad_delete_slice(id))
    }

    /// [`Self::mad_delete_slice`] の別名。
    pub fn delete_mad_slice(&mut self, id: &SliceId) -> Result<()> {
        self.mad_delete_slice(id)
    }

    /// スライスをフレーム位置で分割する（1 履歴）。
    pub fn mad_split_slice(&mut self, id: &SliceId, at: u64) -> Result<SliceId> {
        self.mad_edit(|daw| daw.split_mad_slice(id, at))
    }

    /// [`Self::mad_split_slice`] の別名。
    pub fn split_mad_slice(&mut self, id: &SliceId, at: u64) -> Result<SliceId> {
        self.mad_split_slice(id, at)
    }

    /// 選択スライスを設定する（履歴対象外）。
    pub fn mad_select_slice(&mut self, slice: Option<SliceId>) -> Result<()> {
        self.mad_edit(|daw| daw.mad_select_slice(slice))
    }

    /// [`Self::mad_select_slice`] の別名。
    pub fn select_mad_slice(&mut self, slice: Option<SliceId>) -> Result<()> {
        self.mad_select_slice(slice)
    }

    /// 選択ステップを設定する（履歴対象外、保存対象）。
    pub fn mad_select_step(&mut self, step: usize) -> Result<()> {
        self.mad_edit(|daw| daw.mad_select_step(step))
    }

    /// [`Self::mad_select_step`] の別名。
    pub fn select_mad_step(&mut self, step: usize) -> Result<()> {
        self.mad_select_step(step)
    }

    /// パッドへスライスを割り当てる／解除する（Undo 対象）。
    pub fn mad_assign_pad(&mut self, pad: usize, slice: Option<SliceId>) -> Result<()> {
        self.mad_edit(|daw| daw.mad_assign_pad(pad, slice))
    }

    /// [`Self::mad_assign_pad`] の別名。
    pub fn assign_mad_pad(&mut self, pad: usize, slice: Option<SliceId>) -> Result<()> {
        self.mad_assign_pad(pad, slice)
    }

    /// ステップの ON/OFF を切り替える（Undo 対象）。
    pub fn mad_toggle_step(&mut self, step: usize, selected_slice: Option<SliceId>) -> Result<()> {
        self.mad_edit(|daw| daw.mad_toggle_step(step, selected_slice))
    }

    /// [`Self::mad_toggle_step`] の別名。
    pub fn toggle_mad_step(&mut self, step: usize, selected_slice: Option<SliceId>) -> Result<()> {
        self.mad_toggle_step(step, selected_slice)
    }

    /// ステップ設定を更新する（Undo 対象）。
    pub fn mad_update_step(&mut self, step: usize, update: MadStepUpdate) -> Result<()> {
        self.mad_edit(|daw| daw.mad_update_step(step, update))
    }

    /// [`Self::mad_update_step`] の別名。
    pub fn update_mad_step(&mut self, step: usize, update: MadStepUpdate) -> Result<()> {
        self.mad_update_step(step, update)
    }

    /// ステップのスライスを設定／クリアする。
    pub fn mad_set_step_slice(&mut self, step: usize, slice: Option<SliceId>) -> Result<()> {
        self.mad_edit(|daw| daw.mad_set_step_slice(step, slice))
    }

    /// [`Self::mad_set_step_slice`] の別名。
    pub fn set_mad_step_slice(&mut self, step: usize, slice: Option<SliceId>) -> Result<()> {
        self.mad_set_step_slice(step, slice)
    }

    /// ステップの加算ピッチを設定する。
    pub fn mad_set_step_pitch(&mut self, step: usize, pitch: i8) -> Result<()> {
        self.mad_edit(|daw| daw.mad_set_step_pitch(step, pitch))
    }

    /// [`Self::mad_set_step_pitch`] の別名。
    pub fn set_mad_step_pitch(&mut self, step: usize, pitch: i8) -> Result<()> {
        self.mad_set_step_pitch(step, pitch)
    }

    /// ステップのベロシティを設定する。
    pub fn mad_set_step_velocity(&mut self, step: usize, velocity: u8) -> Result<()> {
        self.mad_edit(|daw| daw.mad_set_step_velocity(step, velocity))
    }

    /// [`Self::mad_set_step_velocity`] の別名。
    pub fn set_mad_step_velocity(&mut self, step: usize, velocity: u8) -> Result<()> {
        self.mad_set_step_velocity(step, velocity)
    }

    /// ステップの ON/OFF を明示設定する。
    pub fn mad_set_step_on(&mut self, step: usize, on: bool) -> Result<()> {
        self.mad_edit(|daw| daw.set_mad_step_on(step, on))
    }

    /// 全ステップを OFF にする（Undo 対象）。
    pub fn mad_clear_pattern(&mut self) -> Result<()> {
        self.mad_edit(|daw| daw.mad_clear_pattern())
    }

    /// [`Self::mad_clear_pattern`] の別名。
    pub fn clear_mad_pattern(&mut self) -> Result<()> {
        self.mad_clear_pattern()
    }

    /// パターン BPM を設定する（20..=400、Undo 対象）。
    pub fn mad_set_bpm(&mut self, bpm: f64) -> Result<()> {
        self.mad_edit(|daw| daw.mad_set_bpm(bpm))
    }

    /// [`Self::mad_set_bpm`] の別名。
    pub fn set_mad_bpm(&mut self, bpm: f64) -> Result<()> {
        self.mad_set_bpm(bpm)
    }

    /// MAD 履歴を 1 操作 Undo する。変更があれば `true`。
    pub fn mad_undo(&mut self) -> bool {
        let before = match self.daw_state() {
            Some(daw) => daw.mad_to_json(),
            None => return false,
        };
        let changed = match self.daw_state_mut() {
            Some(daw) => daw.mad_undo(),
            None => return false,
        };
        if changed {
            let still_changed = self
                .daw_state()
                .is_some_and(|daw| daw.mad_to_json() != before);
            if still_changed {
                self.note_edit(Instant::now());
                self.refresh_output_source();
            }
        }
        changed
    }

    /// MAD 履歴を 1 操作 Redo する。変更があれば `true`。
    pub fn mad_redo(&mut self) -> bool {
        let before = match self.daw_state() {
            Some(daw) => daw.mad_to_json(),
            None => return false,
        };
        let changed = match self.daw_state_mut() {
            Some(daw) => daw.mad_redo(),
            None => return false,
        };
        if changed {
            let still_changed = self
                .daw_state()
                .is_some_and(|daw| daw.mad_to_json() != before);
            if still_changed {
                self.note_edit(Instant::now());
                self.refresh_output_source();
            }
        }
        changed
    }

    /// MAD の Undo 可否。
    pub fn mad_can_undo(&self) -> bool {
        self.daw_state().is_some_and(|d| d.mad_can_undo())
    }

    /// MAD の Redo 可否。
    pub fn mad_can_redo(&self) -> bool {
        self.daw_state().is_some_and(|d| d.mad_can_redo())
    }

    /// スライス 1 件をオフライン・レンダリングする（状態を変更しない）。
    pub fn mad_render_slice(&self, id: &SliceId) -> Result<kss_engine::AudioBuffer> {
        let daw = self.daw_state().ok_or_else(Self::mad_missing)?;
        daw.mad_render_slice(id)
    }

    /// 現パターンを `loops` ループ分オフライン合成する（状態を変更しない）。
    pub fn mad_render_pattern(&self, loops: u32) -> Result<kss_engine::AudioBuffer> {
        let daw = self.daw_state().ok_or_else(Self::mad_missing)?;
        daw.mad_render_pattern(loops)
    }

    /// 現パターンを PCM16 WAV として原子的に書き出す。
    pub fn mad_export_wav(&mut self, loops: u32, path: &std::path::Path) -> Result<String> {
        let daw = self.daw_state().ok_or_else(Self::mad_missing)?;
        daw.mad_export_wav(loops, path)?;
        Ok(format!(
            "音MAD WAV を書き出しました: {} ({} ループ)",
            path.display(),
            loops
        ))
    }

    /// メディア原本の波形ピーク列を返す（読み取り専用）。
    pub fn mad_peaks(&self, media_id: MediaId, columns: usize) -> Result<Vec<MadPeak>> {
        let daw = self.daw_state().ok_or_else(Self::mad_missing)?;
        daw.mad_source_peaks(media_id, columns)
    }

    /// [`Self::mad_peaks`] の別名。
    pub fn mad_source_peaks(&self, media_id: MediaId, columns: usize) -> Result<Vec<MadPeak>> {
        self.mad_peaks(media_id, columns)
    }

    /// メディア原本の無音区間検出結果（自動スライスのプレビュー）を返す。
    pub fn mad_source_ranges(
        &self,
        media_id: MediaId,
        threshold_db: f64,
        min_ms: f64,
    ) -> Result<Vec<FrameRange>> {
        let daw = self.daw_state().ok_or_else(Self::mad_missing)?;
        daw.mad_source_ranges(media_id, threshold_db, min_ms)
    }

    /// 任意パラメータでメディア原本の有音範囲を検出する（読み取り専用）。
    pub fn mad_source_ranges_with_params(
        &self,
        media_id: MediaId,
        params: &SilenceDetectParams,
    ) -> Result<Vec<FrameRange>> {
        let daw = self.daw_state().ok_or_else(Self::mad_missing)?;
        daw.mad_source_ranges_with_params(media_id, params)
    }

    /// レンダリング済みバッファを実時間出力へ接続して再生する。
    fn play_mad_buffer(&mut self, buffer: kss_engine::AudioBuffer, label: &str) -> Result<String> {
        let frames = buffer.frames();
        if frames == 0 {
            return Err(format!("音MAD {label} 試聴: 音声が空です"));
        }
        let sample_rate = buffer.sample_rate();
        let channels = buffer.channels();
        let mut source = BufferBlockSource::new(buffer);
        source.play();
        let source: Box<dyn BlockSource> = Box::new(source);
        let source = match &self.live_handle {
            Some(handle) => handle.wrap_source(source),
            None => source,
        };
        let Some(out) = self.output.as_ref() else {
            return Err("音MAD 試聴: 実時間オーディオ出力が接続されていません".into());
        };
        // レンダリング成功後に既存音源を止めて差し替える（失敗時は元のまま）。
        out.stop_and_wait(std::time::Duration::from_secs(1));
        out.set_source(source);
        self.output_source = Some(OutputSourceKind::Mad);
        self.last_output_position = 0;
        Ok(format!(
            "音MAD {label} 試聴: {frames} frames @ {sample_rate} Hz / {channels} ch"
        ))
    }

    /// スライス 1 件をオフライン合成し、実時間出力で試聴する。
    pub fn mad_preview_slice(&mut self, id: &SliceId) -> Result<String> {
        let buffer = self.mad_render_slice(id)?;
        self.play_mad_buffer(buffer, &format!("スライス {id}"))
    }

    /// [`Self::mad_preview_slice`] の別名。
    pub fn mad_play_slice(&mut self, id: &SliceId) -> Result<String> {
        self.mad_preview_slice(id)
    }

    /// 選択中スライスを試聴する（未選択ならエラー）。
    pub fn mad_preview_selected_slice(&mut self) -> Result<String> {
        let id = self
            .mad_state()
            .and_then(|m| {
                m.selected_slice
                    .clone()
                    .or_else(|| m.slices.first().map(|s| s.id.clone()))
            })
            .ok_or_else(|| "音MAD 試聴: スライスがありません".to_string())?;
        self.mad_preview_slice(&id)
    }

    /// 現パターンを `loops` ループ分オフライン合成し、実時間出力で試聴する。
    pub fn mad_preview_pattern(&mut self, loops: u32) -> Result<String> {
        let buffer = self.mad_render_pattern(loops)?;
        self.play_mad_buffer(buffer, &format!("パターン {loops} ループ"))
    }

    /// [`Self::mad_preview_pattern`] の別名。
    pub fn mad_play_pattern(&mut self, loops: u32) -> Result<String> {
        self.mad_preview_pattern(loops)
    }

    /// 選択スライス（無ければパターン 1 ループ）を試聴する。
    pub fn mad_preview(&mut self) -> Result<String> {
        if let Some(id) = self.mad_state().and_then(|m| m.selected_slice.clone()) {
            self.mad_preview_slice(&id)
        } else {
            self.mad_preview_pattern(1)
        }
    }

    /// 音MAD 試聴を停止する（位置は保持、即時）。
    pub fn mad_stop_preview(&mut self) -> Result<String> {
        if let Some(out) = &self.output {
            out.stop_and_wait(std::time::Duration::from_secs(1));
        }
        self.sync_from_output();
        Ok("音MAD 試聴停止".into())
    }

    /// [`Self::mad_stop_preview`] の別名。
    pub fn mad_preview_stop(&mut self) -> Result<String> {
        self.mad_stop_preview()
    }

    /// [`Self::mad_stop_preview`] の別名（コマンド `mad.stop` 用）。
    pub fn mad_stop(&mut self) -> Result<String> {
        self.mad_stop_preview()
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

    /// 画面鍵盤の状態。
    pub fn keyboard(&self) -> &ScreenKeyboard {
        &self.keyboard
    }

    /// 画面鍵盤を押す（ライブ試聴で即時発音する）。
    ///
    /// 実時間出力が未接続の場合は押下状態だけを保持する。
    /// `velocity` が 0 の場合はノートオフとして扱う。
    pub fn keyboard_press(&mut self, note: u8, velocity: u8) -> Result<String> {
        if note > 127 {
            return Err(format!("MIDI note out of range: {note}"));
        }
        if velocity == 0 {
            return self.keyboard_release(note);
        }
        // 出力はあるが音源が未接続なら、先に試聴可能な音源を接続する。
        if self.output.is_some() && self.output_source.is_none() {
            let _ = self.push_output_source(false);
        }
        if !self.keyboard.press(note) && !self.keyboard.contains(note) {
            return Err(format!("note {note} is outside the on-screen keyboard"));
        }
        if let Some(handle) = &self.live_handle {
            handle.note_on(note, velocity, 0);
        }
        Ok(format!("鍵盤 {} ON (vel {})", note_name(note), velocity))
    }

    /// 画面鍵盤を離す。
    pub fn keyboard_release(&mut self, note: u8) -> Result<String> {
        if note > 127 {
            return Err(format!("MIDI note out of range: {note}"));
        }
        self.keyboard.release(note);
        if let Some(handle) = &self.live_handle {
            handle.note_off(note, 0);
        }
        Ok(format!("鍵盤 {} OFF", note_name(note)))
    }

    /// 押下中の全鍵を離す。
    pub fn keyboard_release_all(&mut self) -> Vec<u8> {
        let released = self.keyboard.release_all();
        if let Some(handle) = &self.live_handle {
            handle.all_notes_off(0);
        }
        released
    }

    /// ライブ試聴バスの音量を設定する（dB、-60..=+24）。
    pub fn set_live_gain_db(&mut self, gain_db: f64) -> Result<String> {
        let gain_db = gain_db.clamp(-60.0, 24.0);
        self.live_gain_db = gain_db;
        if let Some(handle) = &self.live_handle {
            handle.set_master_gain_db(gain_db);
        }
        Ok(format!("ライブ音量 {gain_db:.1} dB"))
    }

    /// 現在のライブバス音量（dB）。
    pub fn live_gain_db(&self) -> f64 {
        self.live_gain_db
    }

    /// 現在発音中の試聴ノート（ポンプ側の公開マスク）。
    pub fn live_active_notes(&self) -> Vec<u8> {
        match &self.live_handle {
            Some(handle) => handle.active_notes(),
            None => Vec::new(),
        }
    }

    /// 外部 MIDI 入力を試行接続する。
    ///
    /// デバイス不在・機能無効・出力未接続でもエラーにせず、状態ラベルを
    /// 返して起動を継続する。`KSS_MIDI_INPUT=off` で明示無効化できる。
    pub fn try_start_midi_input(&mut self) -> String {
        if self.midi_session.is_some() {
            return self.midi_status.clone();
        }
        if std::env::var("KSS_MIDI_INPUT").is_ok_and(|v| v.eq_ignore_ascii_case("off")) {
            self.midi_status = "midi disabled (KSS_MIDI_INPUT=off)".to_string();
            return self.midi_status.clone();
        }
        let Some(handle) = self.live_handle.clone() else {
            self.midi_status = "midi unavailable (live audio output not attached)".to_string();
            return self.midi_status.clone();
        };
        let (status, session) = try_start_external_midi_input(&handle);
        self.midi_status = status.label();
        self.midi_session = session;
        self.midi_status.clone()
    }

    /// 外部 MIDI 入力の状態ラベル。
    pub fn midi_input_status(&self) -> &str {
        &self.midi_status
    }

    /// 外部 MIDI 入力セッションを閉じる。
    pub fn stop_midi_input(&mut self) {
        self.midi_session = None;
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
                    | "score.move_part_up"
                    | "score.move_part_down"
                    | "score.toggle_tie"
                    | "score.toggle_slur"
                    | "score.pitch_up"
                    | "score.pitch_down"
                    | "daw.add_track"
                    | "daw.delete_track"
                    | "daw.toggle_mute"
                    | "daw.toggle_solo"
                    | "daw.split_region"
                    | "daw.delete_region"
                    | "daw.trim_region_end"
                    | "daw.add_note"
                    | "daw.delete_note"
                    | "daw.undo"
                    | "daw.redo"
                    | "daw.toggle_bit_reduction"
                    | "daw.insert_plugin"
                    | "daw.clear_sfz"
                    | "daw.insert_vst3_plugin"
                    | "daw.remove_plugin"
                    | "daw.set_last_plugin_parameter"
                    | "daw.pattern_clear"
                    | "daw.pattern_undo"
                    | "daw.pattern_redo"
                    | "daw.pattern_note_up"
                    | "daw.pattern_note_down"
                    | "daw.pattern_velocity_up"
                    | "daw.pattern_velocity_down"
                    | "retro.add_note"
                    | "retro.delete_note"
                    | "retro.undo"
                    | "retro.redo"
                    | "retro.toggle_bit_reduction"
                    | "retro.pattern_clear"
                    | "retro.pattern_undo"
                    | "retro.pattern_redo"
                    | "retro.pattern_note_up"
                    | "retro.pattern_note_down"
                    | "retro.pattern_velocity_up"
                    | "retro.pattern_velocity_down"
                    | "retro.clear_sfz"
            )
        {
            self.note_edit(Instant::now());
            self.refresh_output_source_forced();
        }
        result
    }

    fn execute_command_inner(&mut self, command_id: &str) -> Result<String> {
        // パターンステップ単位のコマンド（retro.pattern_toggle.<index> 等）。
        if let Some(rest) = command_id
            .strip_prefix("retro.pattern_toggle.")
            .or_else(|| command_id.strip_prefix("daw.pattern_toggle."))
        {
            let index: usize = rest
                .parse()
                .map_err(|_| format!("unknown command: {command_id}"))?;
            return self.retro_pattern_toggle(index);
        }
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
            "daw.add_track" => {
                let state = self
                    .daw_state_mut()
                    .ok_or("daw container not initialized")?;
                let n = state.document().track_count() + 1;
                let id = state.add_track(format!("Track {n}"))?;
                Ok(format!("トラック追加 ({})", id.as_u64()))
            }
            "daw.delete_track" => {
                let state = self
                    .daw_state_mut()
                    .ok_or("daw container not initialized")?;
                let id = state.selected_track().ok_or("no track selected")?;
                state.delete_track(id)?;
                Ok(format!("トラック削除 ({})", id.as_u64()))
            }
            "daw.toggle_mute" => {
                let state = self
                    .daw_state_mut()
                    .ok_or("daw container not initialized")?;
                let id = state.selected_track().ok_or("no track selected")?;
                let next = !state
                    .document()
                    .track(id)
                    .ok_or("selected track missing")?
                    .muted();
                state.set_track_muted(id, next)?;
                Ok(if next {
                    "ミュート ON".into()
                } else {
                    "ミュート OFF".into()
                })
            }
            "daw.toggle_solo" => {
                let state = self
                    .daw_state_mut()
                    .ok_or("daw container not initialized")?;
                let id = state.selected_track().ok_or("no track selected")?;
                let next = !state
                    .document()
                    .track(id)
                    .ok_or("selected track missing")?
                    .solo();
                state.set_track_solo(id, next)?;
                Ok(if next {
                    "ソロ ON".into()
                } else {
                    "ソロ OFF".into()
                })
            }
            "daw.split_region" => {
                let playhead = self.host().transport().position.get();
                let state = self
                    .daw_state_mut()
                    .ok_or("daw container not initialized")?;
                let id = state.selected_region().ok_or("no region selected")?;
                let region = state
                    .document()
                    .region(id)
                    .ok_or("selected region missing")?
                    .clone();
                let start = region.start_sample().get();
                let end = region.end_sample().get();
                let at = if playhead > start && playhead < end {
                    playhead
                } else {
                    start + (end - start) / 2
                };
                let new_id = state.split_region(id, SamplePos(at))?;
                Ok(format!(
                    "リージョン分割 ({}+{})",
                    id.as_u64(),
                    new_id.as_u64()
                ))
            }
            "daw.delete_region" => {
                let state = self
                    .daw_state_mut()
                    .ok_or("daw container not initialized")?;
                let id = state.selected_region().ok_or("no region selected")?;
                state.delete_region(id)?;
                Ok(format!("リージョン削除 ({})", id.as_u64()))
            }
            "daw.trim_region_end" => {
                let state = self
                    .daw_state_mut()
                    .ok_or("daw container not initialized")?;
                let id = state.selected_region().ok_or("no region selected")?;
                let region = state
                    .document()
                    .region(id)
                    .ok_or("selected region missing")?
                    .clone();
                let delta = (state.sample_rate() as u64 / 10).max(1);
                if region.length_samples() <= delta {
                    return Err("trim delta must be smaller than region length".into());
                }
                state.trim_region_end(id, region.length_samples() - delta)?;
                Ok("リージョン末尾をトリム".into())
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
            "daw.insert_vst3_plugin" => self.insert_vst3_plugin(None),
            "daw.remove_plugin" => self.remove_last_plugin(),
            "daw.set_last_plugin_parameter" => self.set_last_plugin_parameter("0", 0.5),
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
            "score.move_part_up" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                let moved = state.move_active_part_up()?;
                Ok(if moved {
                    "パートを上へ移動".into()
                } else {
                    "パートは先頭です".into()
                })
            }
            "score.move_part_down" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                let moved = state.move_active_part_down()?;
                Ok(if moved {
                    "パートを下へ移動".into()
                } else {
                    "パートは末尾です".into()
                })
            }
            "score.rename_part" => {
                // 名前・略称の入力欄はパネル側にあり、コマンドは現在値を再適用しない。
                if self.host.is_initialized(SCORE_EDITOR) {
                    Ok("パート名・略称はパネルの入力欄から適用します".into())
                } else {
                    Err("container score-editor is not initialized".into())
                }
            }
            "score.toggle_tie" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                state.toggle_tie_selected()?;
                Ok("タイを切替".into())
            }
            "score.toggle_slur" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                state.toggle_slur_selected()?;
                Ok("スラーを切替".into())
            }
            "score.toggle_note_input" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                let on = state.toggle_note_input_mode();
                Ok(if on {
                    "キーボード音符入力モード ON".into()
                } else {
                    "キーボード音符入力モード OFF".into()
                })
            }
            "score.pitch_up" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                state.nudge_selected_pitch_steps(1)?;
                Ok("選択音符の音高を上げました".into())
            }
            "score.pitch_down" => {
                let state = self
                    .score_state_mut()
                    .ok_or("score editor not initialized")?;
                state.nudge_selected_pitch_steps(-1)?;
                Ok("選択音符の音高を下げました".into())
            }
            "retro.open" => {
                if self.host.is_initialized(DAW_EDITOR) {
                    Ok("Retro（DAW 統合: パターン＋SFZ音源＋ビット低減）を開く".into())
                } else {
                    Err("DAW container is not initialized".into())
                }
            }
            "retro.add_note" => {
                let state = self
                    .retro_state_mut()
                    .ok_or("daw container not initialized")?;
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
                    .ok_or("daw container not initialized")?;
                state.delete_selected_note()?;
                Ok("Retro ノート削除".into())
            }
            "retro.undo" => {
                let state = self
                    .retro_state_mut()
                    .ok_or("daw container not initialized")?;
                let label = state.undo()?;
                Ok(label)
            }
            "retro.redo" => {
                let state = self
                    .retro_state_mut()
                    .ok_or("daw container not initialized")?;
                let label = state.redo()?;
                Ok(label)
            }
            "retro.toggle_bit_reduction" => {
                let state = self
                    .retro_state_mut()
                    .ok_or("daw container not initialized")?;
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
            "retro.pattern_clear" | "daw.pattern_clear" => {
                let state = self
                    .daw_state_mut()
                    .ok_or("daw container not initialized")?;
                state.pattern_clear();
                self.note_edit(Instant::now());
                Ok("パターンクリア".into())
            }
            "retro.pattern_undo" | "daw.pattern_undo" => {
                let state = self
                    .daw_state_mut()
                    .ok_or("daw container not initialized")?;
                if state.pattern_undo() {
                    Ok("パターン Undo".into())
                } else {
                    Err("パターン Undo 対象がありません".into())
                }
            }
            "retro.pattern_redo" | "daw.pattern_redo" => {
                let state = self
                    .daw_state_mut()
                    .ok_or("daw container not initialized")?;
                if state.pattern_redo() {
                    Ok("パターン Redo".into())
                } else {
                    Err("パターン Redo 対象がありません".into())
                }
            }
            "retro.pattern_note_up" | "daw.pattern_note_up" => self.retro_pattern_nudge_note(1),
            "retro.pattern_note_down" | "daw.pattern_note_down" => {
                self.retro_pattern_nudge_note(-1)
            }
            "retro.pattern_velocity_up" | "daw.pattern_velocity_up" => {
                self.retro_pattern_nudge_velocity(10)
            }
            "retro.pattern_velocity_down" | "daw.pattern_velocity_down" => {
                self.retro_pattern_nudge_velocity(-10)
            }
            "retro.pattern_preview" | "daw.pattern_preview" => self.retro_pattern_preview(1),
            "retro.clear_sfz" => self.clear_retro_sfz(),
            "mad.undo" => {
                if self.mad_undo() {
                    Ok("音MAD Undo".into())
                } else {
                    Err("音MAD Undo 対象がありません".into())
                }
            }
            "mad.redo" => {
                if self.mad_redo() {
                    Ok("音MAD Redo".into())
                } else {
                    Err("音MAD Redo 対象がありません".into())
                }
            }
            "mad.auto_slice" => {
                let ids = self.mad_auto_slice(-45.0, 100.0)?;
                Ok(format!("音MAD 自動スライス: {} 件", ids.len()))
            }
            "mad.pattern_toggle" => {
                let (step, selected) = self
                    .mad_state()
                    .map(|m| (m.pattern.selected_step, m.selected_slice.clone()))
                    .ok_or_else(Self::mad_missing)?;
                self.mad_toggle_step(step, selected)?;
                Ok(format!("音MAD ステップ {} 切替", step + 1))
            }
            "mad.pattern_clear" => {
                self.mad_clear_pattern()?;
                Ok("音MAD パターンクリア".into())
            }
            "mad.preview" => self.mad_preview(),
            "mad.stop" => self.mad_stop_preview(),
            "mad.import_audio"
            | "mad.add_slice"
            | "mad.update_slice"
            | "mad.delete_slice"
            | "mad.assign_pad"
            | "mad.select_slice"
            | "mad.select_step"
            | "mad.pattern_set_slice"
            | "mad.pattern_set_pitch"
            | "mad.pattern_set_velocity"
            | "mad.pattern_set_bpm"
            | "mad.export_wav" => Err(format!(
                "{command_id} は UI から対象と引数を指定して実行してください"
            )),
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

/// X11 で開いた VST3 エディタをアプリ終了時に閉じる。
impl Drop for ShellState {
    fn drop(&mut self) {
        self.close_all_editors();
    }
}

/// OS 選択パスを VST3 として正規化する。
/// `.so` は祖先の `.vst3` バンドルディレクトリへ、バンドル/ディレクトリはそのまま返す。
pub fn normalize_vst3_selection(path: &std::path::Path) -> std::path::PathBuf {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let ext = canonical
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if ext == "so" || ext == "dll" {
        let mut cur = canonical.parent();
        while let Some(ancestor) = cur {
            if ancestor
                .extension()
                .map(|e| e.to_string_lossy().eq_ignore_ascii_case("vst3"))
                .unwrap_or(false)
            {
                return ancestor.to_path_buf();
            }
            cur = ancestor.parent();
        }
    }
    canonical
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_daw_demo_timeline_adds_visible_audio_region_and_stays_clean() {
        let mut state = ShellState::new(ProfileId::Daw).unwrap();
        let tracks_before = state.daw_state().unwrap().timeline_tracks().len();
        let regions_before = state.daw_state().unwrap().timeline_regions().len();
        state.seed_daw_demo_timeline().unwrap();
        let daw = state.daw_state().unwrap();
        assert_eq!(daw.timeline_regions().len(), regions_before + 1);
        assert_eq!(daw.timeline_tracks().len(), tracks_before + 1);
        let demo = daw
            .timeline_regions()
            .into_iter()
            .find(|r| r.name == "Demo Tone.wav")
            .expect("demo audio region");
        assert!(!demo.is_midi);
        assert_eq!(demo.length_samples, 48_000);
        assert!(
            !state.has_unsaved_hint(),
            "demo seed updates saved baseline"
        );
        // 2 回目は既にリージョンがあるため追加しない。
        state.seed_daw_demo_timeline().unwrap();
        assert_eq!(
            state.daw_state().unwrap().timeline_regions().len(),
            regions_before + 1
        );
    }

    #[test]
    fn seed_daw_demo_timeline_is_noop_only_outside_unified_daw() {
        let mut score = ShellState::new(ProfileId::Score).unwrap();
        score.seed_daw_demo_timeline().unwrap();
        assert!(score.daw_state().is_none());
        // Retro は DAW の後方互換エイリアスなので同じ統合ワークスペースで動く。
        let mut retro = ShellState::new(ProfileId::Retro).unwrap();
        assert_eq!(retro.profile(), Some(ProfileId::Daw));
        assert!(retro.daw_state().is_some());
        retro.seed_daw_demo_timeline().unwrap();
        assert!(!retro.daw_state().unwrap().timeline_regions().is_empty());
    }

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

        // Retro は DAW の互換エイリアス。別コンテナ/別状態は作らない。
        state.activate_profile(ProfileId::Retro).unwrap();
        assert_eq!(state.profile(), Some(ProfileId::Daw));
        assert!(!state.host().is_initialized(SCORE_EDITOR));
        assert!(!state.loaded_assets().contains(&"bravura-font"));
        assert!(state.loaded_assets().contains(&"retro-palette"));
        assert!(state.host().is_initialized(DAW_EDITOR));
        assert_eq!(kss_container_api::RETRO_EDITOR, DAW_EDITOR);
        assert!(state.retro_state().is_some());
        assert!(state.daw_state().is_some());

        state.activate_profile(ProfileId::Daw).unwrap();
        assert!(state.host().is_initialized(DAW_EDITOR));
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
        // 統合既定はビット低減 ON（8bit / 24kHz）。
        assert!(state.daw_state().unwrap().bit_reduction().is_some());
        state.execute_command("daw.toggle_bit_reduction").unwrap();
        assert!(state.daw_state().unwrap().bit_reduction().is_none());
        state.execute_command("daw.toggle_bit_reduction").unwrap();
        assert!(state.daw_state().unwrap().bit_reduction().is_some());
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
