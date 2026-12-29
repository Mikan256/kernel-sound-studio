//! DAW 拡張コンテナ（ヘッドレス状態＋エンジン／プラグイン接続）。
//!
//! T6 の範囲:
//! - ピアノロール MIDI 編集（ノート追加・移動・長さ・ベロシティ・削除）。
//!   すべて `kss-core` のコマンド経由で行い、Undo/Redo が成立する。
//! - プラグインホスト統合（[`kss_plugin_host`]）: CLAP 優先、状態保存／復元、
//!   クラッシュ隔離／復旧、レイテンシ報告、PDC。
//! - ビット低減 FX（[`bitcrusher`]）: ビット深度＋サンプルレート低減。
//!
//! UI 非依存（GPUI 型を含まない）。シェルは `kss-app` がマニフェスト経由で束ねる。

pub mod bitcrusher;
pub mod mad;
pub mod pattern;
pub mod piano_roll;
pub mod timeline;

use std::any::Any;
use std::path::{Path, PathBuf};

use kss_container_api::{Container, ContainerManifest, DAW_EDITOR_MANIFEST, HostContext};
use kss_core::{
    Clip, ClipId, ClipKind, Command, Document, Editor, MicroBpm, Note, NoteId, RegionId,
    SampleRate, TickPos, Track, TrackId,
};
use kss_engine::{AudioBuffer, Engine, Playback, render_sfz_offline_ex, validate_sfz_path};

pub use bitcrusher::{BitReducer, BitReductionParams, apply_bit_reduction, quantize_sample};
pub use kss_plugin_host::{
    HostConfig, LatencyReport, MockPlugin, PdcCompensator, PluginBusLayout, PluginDescriptor,
    PluginEvent, PluginEventKind, PluginFormat, PluginHost, PluginId, PluginParameterInfo,
    PluginProgram, PluginProgramsInfo, Vst3Policy, WorkerMode, builtin_descriptor,
    builtin_descriptors, select_preferred_plugin, total_latency_samples,
};
pub use mad::{
    FrameRange, MadError, MadPattern, MadPeak, MadSlice, MadSliceUpdate, MadState, MadStep,
    MadStepUpdate, SilenceDetectParams, SliceId,
};
pub use pattern::{PATTERN_STEPS, PatternLiveEvent, PatternStep, StepPattern};
pub use piano_roll::{NoteRect, PianoRollNote, PianoRollViewport, layout_notes};
pub use timeline::{RegionSummary, TimelineRegion, TimelineTrack, layout_timeline};

/// 状態操作の結果型（表示用文字列）。
pub type Result<T> = std::result::Result<T, String>;

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// プラグインの状態スナップショット（保存／復元用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginStateRecord {
    /// 対象プラグインのディスクリプタ。
    pub descriptor: PluginDescriptor,
    /// プラグインが保存した状態バイト列。
    pub state: Vec<u8>,
    /// 保存時点の報告レイテンシ。
    pub latency_samples: u32,
}

/// レイテンシ報告の集計。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatencySummary {
    /// プラグインごとの報告。
    pub plugins: Vec<LatencyReport>,
    /// 直列チェーンの合計レイテンシ（サンプル）。
    pub total_latency_samples: u32,
}

/// DAW 拡張コンテナの状態本体。
pub struct DawState {
    editor: Editor,
    selected_clip: Option<ClipId>,
    selected_note: Option<NoteId>,
    selected_track: Option<TrackId>,
    selected_region: Option<RegionId>,
    plugin_host: PluginHost,
    chain: Vec<PluginId>,
    bit_reduction: Option<BitReducer>,
    sfz_path: Option<PathBuf>,
    pattern: StepPattern,
    pattern_selected_step: usize,
    mad: MadState,
    playback_dirty: bool,
    last_error: Option<String>,
}

impl std::fmt::Debug for DawState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DawState")
            .field("selected_clip", &self.selected_clip)
            .field("selected_note", &self.selected_note)
            .field("selected_track", &self.selected_track)
            .field("selected_region", &self.selected_region)
            .field("plugin_chain", &self.chain)
            .field("bit_reduction", &self.bit_reduction)
            .field("mad_slices", &self.mad.slices.len())
            .finish_non_exhaustive()
    }
}

impl DawState {
    /// 空ドキュメント（48 kHz / 120 BPM）＋空の MIDI クリップで作る。
    pub fn new() -> Self {
        Self::with_plugin_host(PluginHost::new())
    }

    /// 指定プラグインホストで作る（テスト・埋め込み用）。
    pub fn with_plugin_host(plugin_host: PluginHost) -> Self {
        let doc = Document::with_tempo(
            "Untitled DAW",
            SampleRate::new(48_000).unwrap(),
            MicroBpm::from_bpm_f64(120.0).unwrap(),
        );
        let mut state = Self {
            editor: Editor::new(doc),
            selected_clip: None,
            selected_note: None,
            selected_track: None,
            selected_region: None,
            plugin_host,
            chain: Vec::new(),
            bit_reduction: None,
            sfz_path: None,
            pattern: StepPattern::new(),
            pattern_selected_step: 0,
            mad: MadState::new(),
            playback_dirty: true,
            last_error: None,
        };
        if let Err(e) = state.create_midi_clip("Piano Roll") {
            state.last_error = Some(e);
        }
        // T37: DAW と Retro の統合状態。既定ビット低減（8 bit / 24 kHz）を共有する。
        let _ = state.set_bit_reduction(Some(BitReductionParams {
            bit_depth: 8,
            target_sample_rate: (SampleRate::new(48_000).map(|s| s.get()).unwrap_or(48_000) / 2)
                .max(1),
        }));
        state
    }

    /// 後方互換: 既存の DawState をそのまま返す（旧 RetroState::with_daw_state 互換）。
    pub fn with_daw_state(state: Self) -> Self {
        state
    }

    /// ドキュメント参照。
    pub fn document(&self) -> &Document {
        self.editor.document()
    }

    /// プロジェクト読込でドキュメントを丸ごと差し替える（履歴は空に戻る）。
    /// メディアのハッシュ検証に失敗した場合は現在の状態を変更しない。
    /// プラグインホスト・チェーン・ビット低減設定は保持する。
    pub fn replace_document(&mut self, document: Document) -> Result<()> {
        document.media_store().verify_all().map_err(err)?;
        self.editor.load_document(document);
        self.selected_clip = self.editor.document().clips().next().map(|c| c.id());
        self.selected_note = None;
        self.selected_track = self.editor.document().tracks().next().map(|t| t.id());
        self.selected_region = self.editor.document().regions().next().map(|r| r.id());
        self.playback_dirty = true;
        self.last_error = None;
        Ok(())
    }

    /// サンプルレート（Hz）。
    pub fn sample_rate(&self) -> u32 {
        self.editor.document().tempo_map().sample_rate().get()
    }

    /// 最近のエラー。
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub(crate) fn execute(&mut self, command: Command) -> Result<()> {
        match self.editor.execute(command) {
            Ok(()) => {
                self.last_error = None;
                self.playback_dirty = true;
                Ok(())
            }
            Err(e) => {
                let msg = e.to_string();
                self.last_error = Some(msg.clone());
                Err(msg)
            }
        }
    }

    /// 新しい MIDI クリップ（トラック付き）を作成して選択する。
    pub fn create_midi_clip(&mut self, name: &str) -> Result<ClipId> {
        let track_id = self.editor.document().alloc_track_id();
        let clip_id = self.editor.document().alloc_clip_id();
        self.execute(Command::AddTrack(Track::new(track_id, name)))?;
        self.execute(Command::AddClip(Clip::midi(clip_id, name)))?;
        self.selected_clip = Some(clip_id);
        self.selected_note = None;
        self.selected_track = Some(track_id);
        Ok(clip_id)
    }

    /// 編集対象の MIDI クリップを返す（無ければ作成する）。
    pub fn ensure_midi_clip(&mut self) -> Result<ClipId> {
        if let Some(id) = self.selected_clip
            && self
                .editor
                .document()
                .clip(id)
                .is_some_and(|c| c.kind() == ClipKind::Midi)
        {
            return Ok(id);
        }
        if let Some(id) = self
            .editor
            .document()
            .clips()
            .find(|c| c.kind() == ClipKind::Midi)
            .map(|c| c.id())
        {
            self.selected_clip = Some(id);
            self.selected_note = None;
            return Ok(id);
        }
        self.create_midi_clip("Piano Roll")
    }

    /// 選択中の MIDI クリップ。
    pub fn selected_clip(&self) -> Option<ClipId> {
        self.selected_clip
    }

    /// 選択中のノート。
    pub fn selected_note(&self) -> Option<NoteId> {
        self.selected_note
    }

    /// ノートを選択する（`None` で解除、存在しない ID はエラー）。
    pub fn select_note(&mut self, id: Option<NoteId>) -> Result<()> {
        if let Some(id) = id
            && self.editor.document().note(id).is_none()
        {
            return Err(format!("note {} not found", id.as_u64()));
        }
        self.selected_note = id;
        Ok(())
    }

    /// ノートを選択解除する。
    pub fn clear_selection(&mut self) {
        self.selected_note = None;
    }

    /// 選択中クリップのノート一覧（開始ティック→音高順）。
    pub fn notes(&self) -> Vec<PianoRollNote> {
        let clip_filter = self.selected_clip;
        let mut notes: Vec<PianoRollNote> = self
            .editor
            .document()
            .notes()
            .filter(|n| clip_filter.is_none_or(|cid| n.clip_id() == cid))
            .map(|n| PianoRollNote {
                id: n.id(),
                clip_id: n.clip_id(),
                start_tick: n.start_tick(),
                length_ticks: n.length_ticks(),
                pitch: n.pitch(),
                velocity: n.velocity(),
                selected: self.selected_note == Some(n.id()),
            })
            .collect();
        notes.sort_by_key(|n| (n.start_tick.get(), n.pitch, n.id.as_u64()));
        notes
    }

    /// ノート 1 件を取得する。
    pub fn note(&self, id: NoteId) -> Option<PianoRollNote> {
        let n = self.editor.document().note(id)?;
        Some(PianoRollNote {
            id: n.id(),
            clip_id: n.clip_id(),
            start_tick: n.start_tick(),
            length_ticks: n.length_ticks(),
            pitch: n.pitch(),
            velocity: n.velocity(),
            selected: self.selected_note == Some(n.id()),
        })
    }

    /// ノートを追加する（Undo 対象コマンド）。
    pub fn add_note(
        &mut self,
        start_tick: TickPos,
        length_ticks: u64,
        pitch: u8,
        velocity: u8,
    ) -> Result<NoteId> {
        let clip_id = self.ensure_midi_clip()?;
        let id = self.editor.document().alloc_note_id();
        let note =
            Note::new(id, clip_id, start_tick, length_ticks, pitch, velocity).map_err(err)?;
        self.execute(Command::AddNote(note))?;
        self.selected_note = Some(id);
        Ok(id)
    }

    /// ノートの内容を更新する（Undo 対象コマンド）。
    pub fn update_note(
        &mut self,
        id: NoteId,
        start_tick: TickPos,
        length_ticks: u64,
        pitch: u8,
        velocity: u8,
    ) -> Result<()> {
        if self.editor.document().note(id).is_none() {
            return Err(format!("note {} not found", id.as_u64()));
        }
        self.execute(Command::UpdateNote {
            id,
            start_tick,
            length_ticks,
            pitch,
            velocity,
        })
    }

    /// ノートを移動する（開始ティック・音高。長さ・ベロシティは保持）。
    pub fn move_note(&mut self, id: NoteId, start_tick: TickPos, pitch: u8) -> Result<()> {
        let old = self
            .note(id)
            .ok_or_else(|| format!("note {} not found", id.as_u64()))?;
        self.update_note(id, start_tick, old.length_ticks, pitch, old.velocity)
    }

    /// ノートの長さを変更する（リサイズ）。
    pub fn resize_note(&mut self, id: NoteId, length_ticks: u64) -> Result<()> {
        let old = self
            .note(id)
            .ok_or_else(|| format!("note {} not found", id.as_u64()))?;
        self.update_note(id, old.start_tick, length_ticks, old.pitch, old.velocity)
    }

    /// ノートのベロシティを変更する。
    pub fn set_velocity(&mut self, id: NoteId, velocity: u8) -> Result<()> {
        let old = self
            .note(id)
            .ok_or_else(|| format!("note {} not found", id.as_u64()))?;
        self.update_note(id, old.start_tick, old.length_ticks, old.pitch, velocity)
    }

    /// ノートを削除する（Undo 対象コマンド）。
    pub fn delete_note(&mut self, id: NoteId) -> Result<()> {
        if self.editor.document().note(id).is_none() {
            return Err(format!("note {} not found", id.as_u64()));
        }
        self.execute(Command::RemoveNote(id))?;
        if self.selected_note == Some(id) {
            self.selected_note = None;
        }
        Ok(())
    }

    /// 選択中ノートを削除する。
    pub fn delete_selected_note(&mut self) -> Result<()> {
        let id = self.selected_note.ok_or("no note selected")?;
        self.delete_note(id)
    }

    /// Undo する。
    pub fn undo(&mut self) -> Result<String> {
        let label = self.editor.undo().map_err(err)?;
        self.playback_dirty = true;
        self.fix_selection_after_history();
        Ok(label)
    }

    /// Redo する。
    pub fn redo(&mut self) -> Result<String> {
        let label = self.editor.redo().map_err(err)?;
        self.playback_dirty = true;
        self.fix_selection_after_history();
        Ok(label)
    }

    /// 現在の SFZ 音源パス（未指定なら `None`）。
    pub fn sfz_path(&self) -> Option<&Path> {
        self.sfz_path.as_deref()
    }

    /// SFZ 音源を設定する。未指定・存在しないファイルは明示エラー。
    pub fn set_sfz_path(&mut self, path: impl AsRef<Path>) -> Result<()> {
        let result = validate_sfz_path(path.as_ref());
        match result {
            Ok(path) => {
                self.sfz_path = Some(path);
                self.playback_dirty = true;
                self.last_error = None;
                Ok(())
            }
            Err(e) => {
                let msg = e.to_string();
                self.last_error = Some(msg.clone());
                Err(msg)
            }
        }
    }

    /// SFZ 音源の設定を解除する。
    pub fn clear_sfz_path(&mut self) {
        self.sfz_path = None;
        self.playback_dirty = true;
    }

    /// プロジェクト復元用に SFZ パスを設定する（存在検証なし）。
    ///
    /// ファイルが移動している場合はパスだけを保持し、再生時に明示エラーになる。
    /// これによりプロジェクトを開くこと自体は失敗せず、再リンク後に再利用できる。
    pub fn restore_sfz_path(&mut self, path: Option<PathBuf>) {
        self.sfz_path = path;
        self.playback_dirty = true;
    }

    /// 実時間再生用にドキュメントから Playback を構築する（MIDI ノート）。
    ///
    /// SFZ 音源が設定されていれば `sfizz_render` でオフラインレンダして取り込む。
    /// ノートがあるのに SFZ 未指定・未検出なら明示エラーを返す。
    /// ビット低減 FX が有効な場合は呼び出し側がパラメータを
    /// [`Self::bit_reduction`] から読み、後段処理として適用する。
    /// プラグインチェーンの実時間処理はオフライン経路のまま。
    pub fn build_playback(&mut self) -> Result<Playback> {
        let engine = match self.build_engine() {
            Ok(engine) => engine,
            Err(e) => {
                self.last_error = Some(e.clone());
                return Err(e);
            }
        };
        let playback = Playback::new(engine).map_err(err)?;
        self.playback_dirty = false;
        Ok(playback)
    }

    fn build_engine(&self) -> Result<Engine> {
        let doc = self.editor.document();
        match &self.sfz_path {
            Some(path) => Engine::from_document_with_sfz(doc, path).map_err(err),
            None if doc.note_count() > 0 => Err(err(kss_engine::EngineError::SfzNotSpecified)),
            None => Engine::from_document(doc).map_err(err),
        }
    }

    /// 現在の設定でオフラインプレビュー音声をレンダする（SFZ＋ビット低減込み）。
    pub fn render_preview_buffer(&self, frames: u64) -> Result<AudioBuffer> {
        let engine = self.build_engine()?;
        let rendered = engine.render_offline(frames).map_err(err)?;
        match self.bit_reduction() {
            Some(params) => apply_bit_reduction(&rendered, &params).map_err(err),
            None => Ok(rendered),
        }
    }

    /// Playback の再構築が必要か（ノート編集・Undo 等の後）。
    pub fn playback_dirty(&self) -> bool {
        self.playback_dirty
    }

    /// Undo 可能か。
    pub fn can_undo(&self) -> bool {
        self.editor.history().can_undo()
    }

    /// Redo 可能か。
    pub fn can_redo(&self) -> bool {
        self.editor.history().can_redo()
    }

    fn fix_selection_after_history(&mut self) {
        let clip_gone = self
            .selected_clip
            .is_none_or(|id| self.editor.document().clip(id).is_none());
        if clip_gone {
            self.selected_clip = self
                .editor
                .document()
                .clips()
                .find(|c| c.kind() == ClipKind::Midi)
                .map(|c| c.id());
            self.selected_note = None;
        }
        let note_gone = self
            .selected_note
            .is_some_and(|id| self.editor.document().note(id).is_none());
        if note_gone {
            self.selected_note = None;
        }
        let track_gone = self
            .selected_track
            .is_some_and(|id| self.editor.document().track(id).is_none());
        if track_gone {
            self.selected_track = self.editor.document().tracks().next().map(|t| t.id());
        }
        let region_gone = self
            .selected_region
            .is_some_and(|id| self.editor.document().region(id).is_none());
        if region_gone {
            self.selected_region = self.editor.document().regions().next().map(|r| r.id());
        }
    }

    /// ピアノロールの表示矩形へ写像する。
    pub fn layout_notes(&self, viewport: &PianoRollViewport) -> Vec<NoteRect> {
        layout_notes(&self.notes(), viewport)
    }

    // ---- プラグインホスト ----

    /// プラグインホスト参照。
    pub fn plugin_host(&self) -> &PluginHost {
        &self.plugin_host
    }

    /// プラグインホスト可変参照。
    pub fn plugin_host_mut(&mut self) -> &mut PluginHost {
        &mut self.plugin_host
    }

    /// プラグインをロードして直列チェーンへ追加する。
    pub fn load_plugin(&mut self, descriptor: &PluginDescriptor) -> Result<PluginId> {
        let id = self.plugin_host.load(descriptor).map_err(err)?;
        self.chain.push(id);
        Ok(id)
    }

    /// 保存状態からプラグインをロードしてチェーンへ追加する。
    pub fn load_plugin_with_state(
        &mut self,
        descriptor: &PluginDescriptor,
        state: &[u8],
    ) -> Result<PluginId> {
        let id = self
            .plugin_host
            .load_with_state(descriptor, Some(state))
            .map_err(err)?;
        self.chain.push(id);
        Ok(id)
    }

    /// チェーン内のプラグイン ID。
    pub fn plugin_chain(&self) -> &[PluginId] {
        &self.chain
    }

    /// チェーンをクリアする（ホスト上のインスタンスは残る）。
    pub fn clear_plugin_chain(&mut self) {
        self.chain.clear();
    }

    /// チェーンの末尾プラグインを外す（ホスト上のインスタンスは残る）。
    pub fn remove_last_plugin(&mut self) -> Option<PluginId> {
        self.chain.pop()
    }

    /// プラグインのパラメータを設定する。
    pub fn set_plugin_parameter(&mut self, id: PluginId, key: &str, value: f64) -> Result<()> {
        self.plugin_host.set_parameter(id, key, value).map_err(err)
    }

    /// プラグイン状態を保存する。
    pub fn save_plugin_state(&mut self, id: PluginId) -> Result<Vec<u8>> {
        self.plugin_host.save_state(id).map_err(err)
    }

    /// プラグイン状態を復元する。
    pub fn load_plugin_state(&mut self, id: PluginId, state: &[u8]) -> Result<()> {
        self.plugin_host.load_state(id, state).map_err(err)
    }

    /// クラッシュしたプラグインを復旧する。
    pub fn recover_plugin(&mut self, id: PluginId) -> Result<bool> {
        self.plugin_host.recover_plugin(id).map_err(err)
    }

    /// チェーン全プラグインの状態を保存したレコード列を作る。
    pub fn plugin_state_records(&mut self) -> Result<Vec<PluginStateRecord>> {
        let ids = self.chain.clone();
        let mut records = Vec::with_capacity(ids.len());
        for id in ids {
            let descriptor = self
                .plugin_host
                .descriptor(id)
                .cloned()
                .ok_or_else(|| format!("unknown plugin {id}"))?;
            let state = self.plugin_host.save_state(id).map_err(err)?;
            let latency_samples = self.plugin_host.latency_samples(id).map_err(err)?;
            records.push(PluginStateRecord {
                descriptor,
                state,
                latency_samples,
            });
        }
        Ok(records)
    }

    /// 最後に保存された状態キャッシュからレコード列を作る（共有参照用）。
    ///
    /// キャッシュはロード時・`save_state` 時・パラメータ設定時に同期される。
    /// 処理中に変化する内部状態（遅延ライン等）はプラグイン自身の状態形式に
    /// 含まれる範囲でのみ保持される。
    pub fn plugin_state_records_cached(&self) -> Vec<PluginStateRecord> {
        self.chain
            .iter()
            .filter_map(|id| {
                let descriptor = self.plugin_host.descriptor(*id)?.clone();
                let state = self
                    .plugin_host
                    .last_saved_state(*id)
                    .unwrap_or_default()
                    .to_vec();
                let latency_samples = self
                    .plugin_host
                    .latency_samples(*id)
                    .unwrap_or(descriptor.latency_samples);
                Some(PluginStateRecord {
                    descriptor,
                    state,
                    latency_samples,
                })
            })
            .collect()
    }

    /// レコード列からチェーンと状態を復元する。
    pub fn restore_plugin_chain(&mut self, records: &[PluginStateRecord]) -> Result<()> {
        let mut ids = Vec::with_capacity(records.len());
        for record in records {
            let id = self
                .plugin_host
                .load_with_state(&record.descriptor, Some(&record.state))
                .map_err(err)?;
            ids.push(id);
        }
        self.chain = ids;
        Ok(())
    }

    /// 直列チェーンの合計レイテンシ。
    pub fn total_latency_samples(&self) -> Result<u32> {
        let mut latencies = Vec::with_capacity(self.chain.len());
        for &id in &self.chain {
            latencies.push(self.plugin_host.latency_samples(id).map_err(err)?);
        }
        Ok(total_latency_samples(&latencies))
    }

    /// レイテンシ報告の集計。
    pub fn latency_summary(&self) -> Result<LatencySummary> {
        let mut plugins = Vec::with_capacity(self.chain.len());
        let mut latencies = Vec::with_capacity(self.chain.len());
        for &id in &self.chain {
            let report = self.plugin_host.latency_report(id).map_err(err)?;
            latencies.push(report.latency_samples);
            plugins.push(report);
        }
        Ok(LatencySummary {
            plugins,
            total_latency_samples: total_latency_samples(&latencies),
        })
    }

    // ---- ビット低減 FX ----

    /// ビット低減 FX を設定する（`None` で解除）。
    pub fn set_bit_reduction(&mut self, params: Option<BitReductionParams>) -> Result<()> {
        self.playback_dirty = true;
        self.bit_reduction = match params {
            Some(p) => Some(BitReducer::new(p, self.sample_rate()).map_err(err)?),
            None => None,
        };
        Ok(())
    }

    /// 現在のビット低減パラメータ。
    pub fn bit_reduction(&self) -> Option<BitReductionParams> {
        self.bit_reduction.as_ref().map(BitReducer::params)
    }

    /// プラグインチェーン→ビット低減の順で音声を処理する。
    pub fn process_audio_with_events(
        &mut self,
        samples: &mut [f32],
        channels: u16,
        sample_rate: u32,
        events: &[PluginEvent],
    ) -> Result<()> {
        let chain = self.chain.clone();
        for id in chain {
            self.plugin_host
                .process_block(id, samples, channels, sample_rate, events)
                .map_err(err)?;
        }
        if let Some(reducer) = self.bit_reduction.as_mut() {
            reducer.process_in_place(samples, channels).map_err(err)?;
        }
        Ok(())
    }

    /// イベント無しで音声を処理する。
    pub fn process_audio(
        &mut self,
        samples: &mut [f32],
        channels: u16,
        sample_rate: u32,
    ) -> Result<()> {
        self.process_audio_with_events(samples, channels, sample_rate, &[])
    }

    /// ドライ（バイパス）とウェット（チェーン）を PDC で整列してミックスする。
    ///
    /// チェーンの合計レイテンシ `L` に合わせてドライパスを `L` フレーム遅延させ、
    /// インパルス等のタイミングを揃える（単発ブロック用）。
    pub fn render_pdc_mix(
        &mut self,
        input: &[f32],
        channels: u16,
        sample_rate: u32,
        events: &[PluginEvent],
    ) -> Result<Vec<f32>> {
        let latency = self.total_latency_samples()?;
        let mut wet = input.to_vec();
        self.process_audio_with_events(&mut wet, channels, sample_rate, events)?;
        let mut pdc = PdcCompensator::new(&[latency, 0], channels as usize).map_err(err)?;
        let aligned_wet = pdc.process_path(0, &wet).map_err(err)?;
        let aligned_dry = pdc.process_path(1, input).map_err(err)?;
        Ok(aligned_wet
            .iter()
            .zip(aligned_dry.iter())
            .map(|(w, d)| w + d)
            .collect())
    }

    /// バッファへビット低減 FX のみを適用するヘルパ。
    pub fn render_bit_reduced(
        &self,
        buffer: &AudioBuffer,
        params: BitReductionParams,
    ) -> Result<AudioBuffer> {
        apply_bit_reduction(buffer, &params).map_err(err)
    }

    // ---- ステップ／パターン入力（T13 Retro 機能を統合） ----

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
    pub fn pattern_live_schedule(&self, loops: usize) -> Vec<PatternLiveEvent> {
        self.pattern
            .to_live_schedule(self.sample_rate(), loops, 0.9, 0)
    }
}

impl Default for DawState {
    fn default() -> Self {
        Self::new()
    }
}

/// `kss-container-api` の契約に載せた DAW 拡張コンテナ。
pub struct DawContainer {
    state: DawState,
    initialized: bool,
    init_count: u32,
}

impl std::fmt::Debug for DawContainer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DawContainer")
            .field("state", &self.state)
            .field("initialized", &self.initialized)
            .field("init_count", &self.init_count)
            .finish()
    }
}

impl DawContainer {
    /// 空の DAW 状態で作る。
    pub fn new() -> Self {
        Self {
            state: DawState::new(),
            initialized: false,
            init_count: 0,
        }
    }

    /// 状態を指定して作る。
    pub fn with_state(state: DawState) -> Self {
        Self {
            state,
            initialized: false,
            init_count: 0,
        }
    }

    /// 状態参照。
    pub fn state(&self) -> &DawState {
        &self.state
    }

    /// 状態可変参照。
    pub fn state_mut(&mut self) -> &mut DawState {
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

impl Default for DawContainer {
    fn default() -> Self {
        Self::new()
    }
}

impl Container for DawContainer {
    fn manifest(&self) -> &'static ContainerManifest {
        &DAW_EDITOR_MANIFEST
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
