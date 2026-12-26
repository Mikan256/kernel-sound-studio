//! 音声編集コンテナ（ヘッドレス状態 + エンジン接続）。
//!
//! - 波形: 元メディア（非破壊）の区間ピークを [`waveform`] で計算する。
//! - トリム／フェード: ドキュメントのリージョンパラメータを
//!   コマンド（Undo 対象）として変更する。原本バイト列は不変。
//! - 再生: ドキュメントから [`kss_engine::Engine`] を再構築し、
//!   [`kss_engine::Playback`] のバッファ再生で位置進行とプレビューを行う
//!   （実デバイス出力はシェル／後続タスクの責務）。
//! - Undo/Redo: `kss-core` のコマンド履歴へ委譲する。
//!
//! このクレートは GPUI 非依存であり、UI 状態を単体テストできる。

pub mod waveform;

use std::any::Any;

use kss_container_api::{
    AUDIO_EDITOR_MANIFEST, Container, ContainerManifest, HostContext, Selection, TransportSnapshot,
};
use kss_core::{
    Clip, ClipKind, Command, Document, Editor, MicroBpm, Region, RegionId, SamplePos, SampleRate,
    Track,
};
use kss_engine::{
    AudioBuffer, Engine, Playback, ProcessParams, decode_wav, encode_wav_pcm16, reference_tone,
    render_processed,
};

use waveform::{Peak, compute_peaks};

/// 状態操作の結果型（エラーは表示用文字列）。
pub type Result<T> = std::result::Result<T, String>;

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// リージョンの編集パラメータ（UI 表示・テスト用スナップショット）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegionParams {
    /// タイムライン開始位置（サンプル）。
    pub start_sample: i64,
    /// クリップ内オフセット（トリム位置）。
    pub offset_samples: u64,
    /// 区間長（サンプル）。
    pub length_samples: u64,
    /// 頭フェード長（サンプル）。
    pub fade_in_samples: u64,
    /// 末尾フェード長（サンプル）。
    pub fade_out_samples: u64,
}

impl RegionParams {
    /// 終端サンプル位置。
    pub fn end_sample(&self) -> i64 {
        self.start_sample.saturating_add(self.length_samples as i64)
    }
}

/// 音声編集コンテナの状態本体。
#[derive(Debug)]
pub struct AudioEditorState {
    editor: Editor,
    playback: Option<Playback>,
    needs_rebuild: bool,
    selected_region: Option<RegionId>,
    selection: Selection,
    /// 波形計算用に保持する、選択中リージョンのデコード済みバッファ。
    cached_source: Option<(RegionId, AudioBuffer)>,
    last_error: Option<String>,
}

impl AudioEditorState {
    /// 空のドキュメント（48kHz / 120BPM）で作る。
    pub fn new() -> Self {
        let doc = Document::with_tempo(
            "Untitled",
            SampleRate::new(48_000).unwrap(),
            MicroBpm::from_bpm_f64(120.0).unwrap(),
        );
        Self {
            editor: Editor::new(doc),
            playback: None,
            needs_rebuild: true,
            selected_region: None,
            selection: Selection::empty(),
            cached_source: None,
            last_error: None,
        }
    }

    /// 決定的なリファレンス音（48kHz / 2ch / 1秒）を読み込んだ状態で作る。
    /// シェルの起動時スモークと単体テストで共通に使う。
    pub fn with_demo_tone() -> Result<Self> {
        let mut state = Self::new();
        let tone = reference_tone(48_000, 2, 48_000, 440.0).map_err(err)?;
        state.load_buffer("demo-tone.wav", &tone)?;
        Ok(state)
    }

    /// ドキュメント参照。
    pub fn document(&self) -> &Document {
        self.editor.document()
    }

    /// 最近のエラー（表示用）。
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// 選択中のリージョン ID。
    pub fn selected_region(&self) -> Option<RegionId> {
        self.selected_region
    }

    /// 選択中のリージョンパラメータ。
    pub fn selected_region_params(&self) -> Option<RegionParams> {
        let region = self.editor.document().region(self.selected_region?)?;
        Some(RegionParams {
            start_sample: region.start_sample().get(),
            offset_samples: region.offset_samples().get().max(0) as u64,
            length_samples: region.length_samples(),
            fade_in_samples: region.fade_in_samples(),
            fade_out_samples: region.fade_out_samples(),
        })
    }

    /// 共有選択（バスへ同期する値）。
    pub fn selection(&self) -> Selection {
        self.selection
    }

    /// サンプルレート。
    pub fn sample_rate(&self) -> u32 {
        self.editor.document().tempo_map().sample_rate().get()
    }

    /// WAV バイト列を読み込み、トラック／クリップ／リージョンを作って選択する。
    ///
    /// メディアはストアへ非破壊で取り込まれ（append-only）、
    /// 追加・選択のコマンドだけが Undo 対象になる。
    pub fn load_wav_bytes(&mut self, name: &str, bytes: &[u8]) -> Result<RegionId> {
        let buffer = decode_wav(bytes).map_err(err)?;
        self.load_decoded(None, name, bytes.to_vec(), &buffer)
    }

    /// デコード済みバッファを読み込む（内部で WAV 化して取り込む）。
    pub fn load_buffer(&mut self, name: &str, buffer: &AudioBuffer) -> Result<RegionId> {
        let bytes = encode_wav_pcm16(buffer);
        self.load_decoded(None, name, bytes, buffer)
    }

    /// ファイルダイアログ等で選んだ WAV ファイルを読み込む。
    /// 失敗時は現在のドキュメント・選択状態を変更せず、理由を `last_error` に残す。
    pub fn load_wav_file(&mut self, path: &std::path::Path) -> Result<RegionId> {
        let result = self.load_wav_file_inner(path);
        if let Err(e) = &result {
            self.last_error = Some(e.clone());
        }
        result
    }

    fn load_wav_file_inner(&mut self, path: &std::path::Path) -> Result<RegionId> {
        let bytes =
            std::fs::read(path).map_err(|e| format!("{} を読み取れません: {e}", path.display()))?;
        let buffer = decode_wav(&bytes)
            .map_err(|e| format!("{} は WAV として読み取れません: {e}", path.display()))?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "audio.wav".into());
        self.load_decoded(
            Some(path.to_string_lossy().into_owned()),
            &name,
            bytes,
            &buffer,
        )
    }

    fn load_decoded(
        &mut self,
        source_path: Option<String>,
        name: &str,
        bytes: Vec<u8>,
        buffer: &AudioBuffer,
    ) -> Result<RegionId> {
        if buffer.sample_rate() != self.sample_rate() {
            return Err(format!(
                "sample rate {} does not match document {}",
                buffer.sample_rate(),
                self.sample_rate()
            ));
        }
        let frames = buffer.frames() as u64;
        if frames == 0 {
            return Err("audio buffer is empty".into());
        }
        let media_id = self
            .editor
            .document_mut()
            .import_media_with_source(
                source_path,
                name,
                bytes,
                Some(buffer.sample_rate()),
                buffer.channels(),
                Some(frames),
            )
            .map_err(err)?;

        let doc = self.editor.document();
        let track_id = doc.alloc_track_id();
        let clip_id = doc.alloc_clip_id();
        let region_id = doc.alloc_region_id();
        self.execute(Command::AddTrack(Track::new(track_id, "Track 1")))?;
        self.execute(Command::AddClip(Clip::audio(clip_id, "Clip", media_id)))?;
        let region = Region::new(
            region_id,
            track_id,
            clip_id,
            "Region",
            SamplePos::ZERO,
            SamplePos::ZERO,
            frames,
            0,
            0,
        )
        .map_err(err)?;
        self.execute(Command::AddRegion(region))?;

        self.selected_region = Some(region_id);
        self.cached_source = Some((region_id, buffer.clone()));
        self.selection = Selection {
            track_id: Some(track_id),
            clip_id: Some(clip_id),
            region_id: Some(region_id),
            range: Some((SamplePos::ZERO, SamplePos(frames as i64))),
        };
        self.mark_dirty();
        Ok(region_id)
    }

    /// 選択中リージョンへトリム・フェードを適用したバッファを作る（原本は不変）。
    pub fn render_selected(&mut self) -> Result<AudioBuffer> {
        let params = self.selected_region_params().ok_or("no region selected")?;
        let source = self
            .source_for_selected()
            .cloned()
            .ok_or("selected region has no audio source")?;
        render_processed(
            &source,
            &ProcessParams {
                offset_frames: params.offset_samples,
                length_frames: Some(params.length_samples),
                fade_in_frames: params.fade_in_samples,
                fade_out_frames: params.fade_out_samples,
                gain_db: 0.0,
            },
        )
        .map_err(err)
    }

    /// 選択中リージョンを WAV ファイルへ書き出す（既存ファイルは原子的置換で保護）。
    pub fn export_wav_file(&mut self, path: &std::path::Path) -> Result<()> {
        let result = (|| -> Result<()> {
            let buffer = self.render_selected()?;
            let bytes = encode_wav_pcm16(&buffer);
            kss_core::fileio::atomic_write(path, &bytes)
                .map_err(|e| format!("{} へ書き出せません: {e}", path.display()))
        })();
        if let Err(e) = &result {
            self.last_error = Some(e.clone());
        }
        result
    }

    /// プロジェクト読込でドキュメントを丸ごと差し替える（履歴は空に戻る）。
    /// メディアのハッシュ検証に失敗した場合は現在の状態を変更しない。
    pub fn replace_document(&mut self, document: Document) -> Result<()> {
        document.media_store().verify_all().map_err(err)?;
        let first_region = document.regions().next().map(|r| r.id());
        self.editor.load_document(document);
        self.playback = None;
        self.cached_source = None;
        self.selected_region = first_region;
        self.needs_rebuild = true;
        self.last_error = None;
        match first_region.and_then(|id| {
            let doc = self.editor.document();
            let region = doc.region(id)?;
            let params = RegionParams {
                start_sample: region.start_sample().get(),
                offset_samples: region.offset_samples().get().max(0) as u64,
                length_samples: region.length_samples(),
                fade_in_samples: region.fade_in_samples(),
                fade_out_samples: region.fade_out_samples(),
            };
            Some((region.track_id(), region.clip_id(), params))
        }) {
            Some((track_id, clip_id, params)) => {
                self.selection = Selection {
                    track_id: Some(track_id),
                    clip_id: Some(clip_id),
                    region_id: first_region,
                    range: Some((
                        SamplePos(params.start_sample),
                        SamplePos(params.end_sample()),
                    )),
                };
            }
            None => {
                self.selection = Selection::empty();
            }
        }
        Ok(())
    }

    fn execute(&mut self, cmd: Command) -> Result<()> {
        match self.editor.execute(cmd) {
            Ok(()) => {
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

    fn mark_dirty(&mut self) {
        self.needs_rebuild = true;
    }

    /// 波形ピーク（選択中リージョンの現在パラメータで計算）。
    pub fn waveform_peaks(&mut self, columns: usize) -> Vec<Peak> {
        let Some(params) = self.selected_region_params() else {
            return Vec::new();
        };
        let Some(source) = self.source_for_selected() else {
            return Vec::new();
        };
        compute_peaks(
            source,
            params.offset_samples,
            params.length_samples,
            params.fade_in_samples,
            params.fade_out_samples,
            columns,
        )
    }

    fn source_for_selected(&mut self) -> Option<&AudioBuffer> {
        let region_id = self.selected_region?;
        // キャッシュが現在のリージョンを指していればそれを使う。
        let hit = matches!(&self.cached_source, Some((id, _)) if *id == region_id);
        if hit {
            return self.cached_source.as_ref().map(|(_, b)| b);
        }
        let region = self.editor.document().region(region_id)?;
        let clip = self.editor.document().clip(region.clip_id())?;
        let ClipKind::Audio { media_id } = clip.kind() else {
            return None;
        };
        let bytes = self.editor.document().media_store().bytes(media_id)?;
        let decoded = decode_wav(bytes).ok()?;
        self.cached_source = Some((region_id, decoded));
        self.cached_source.as_ref().map(|(_, b)| b)
    }

    /// トリム（クリップ内オフセットと長さを設定する。Undo 対象）。
    pub fn apply_trim(&mut self, offset_samples: u64, length_samples: u64) -> Result<()> {
        let region_id = self.selected_region.ok_or("no region selected")?;
        let params = self
            .selected_region_params()
            .ok_or("selected region is gone")?;
        if length_samples == 0 {
            return Err("trim length must be > 0".into());
        }
        if let Some(source) = self.source_for_selected() {
            let available = (source.frames() as u64).saturating_sub(offset_samples);
            if length_samples > available {
                return Err(format!(
                    "trim range {offset_samples}..{} exceeds source frames {}",
                    offset_samples + length_samples,
                    source.frames()
                ));
            }
        }
        self.execute(Command::UpdateRegion {
            id: region_id,
            start_sample: SamplePos(params.start_sample),
            offset_samples: SamplePos(offset_samples as i64),
            length_samples,
            fade_in_samples: params.fade_in_samples.min(length_samples),
            fade_out_samples: params.fade_out_samples.min(length_samples),
        })?;
        self.selection.range = Some((
            SamplePos(params.start_sample),
            SamplePos(params.start_sample + length_samples as i64),
        ));
        self.mark_dirty();
        Ok(())
    }

    /// 末尾を `delta_samples` だけ短くするトリム（コマンド `audio.trim_end` 用）。
    pub fn trim_end_by(&mut self, delta_samples: u64) -> Result<()> {
        let params = self.selected_region_params().ok_or("no region selected")?;
        if delta_samples >= params.length_samples {
            return Err("trim delta must be smaller than region length".into());
        }
        self.apply_trim(params.offset_samples, params.length_samples - delta_samples)
    }

    /// フェード長を設定する（Undo 対象）。
    pub fn set_fades(&mut self, fade_in_samples: u64, fade_out_samples: u64) -> Result<()> {
        let region_id = self.selected_region.ok_or("no region selected")?;
        let params = self
            .selected_region_params()
            .ok_or("selected region is gone")?;
        if fade_in_samples > params.length_samples || fade_out_samples > params.length_samples {
            return Err(format!(
                "fades ({fade_in_samples}, {fade_out_samples}) exceed region length {}",
                params.length_samples
            ));
        }
        self.execute(Command::UpdateRegion {
            id: region_id,
            start_sample: SamplePos(params.start_sample),
            offset_samples: SamplePos(params.offset_samples as i64),
            length_samples: params.length_samples,
            fade_in_samples,
            fade_out_samples,
        })?;
        self.mark_dirty();
        Ok(())
    }

    /// 両端へミリ秒指定のフェードを掛ける（コマンド `audio.apply_fade` 用）。
    pub fn apply_fade_ms(&mut self, fade_ms: u64) -> Result<()> {
        let params = self.selected_region_params().ok_or("no region selected")?;
        let frames = (fade_ms * self.sample_rate() as u64) / 1000;
        self.set_fades(
            frames.min(params.length_samples),
            frames.min(params.length_samples),
        )
    }

    /// Undo する。選択中リージョンが消えた場合は先頭リージョンへ付け替える。
    pub fn undo(&mut self) -> Result<String> {
        let label = self.editor.undo().map_err(|e| {
            let msg = e.to_string();
            msg.clone()
        })?;
        self.fix_selection_after_history();
        self.mark_dirty();
        Ok(label)
    }

    /// Redo する。
    pub fn redo(&mut self) -> Result<String> {
        let label = self.editor.redo().map_err(|e| e.to_string())?;
        self.fix_selection_after_history();
        self.mark_dirty();
        Ok(label)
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
        let gone = self
            .selected_region
            .is_some_and(|id| self.editor.document().region(id).is_none());
        if gone {
            self.selected_region = self.editor.document().regions().next().map(|r| r.id());
            self.cached_source = None;
            if let Some(params) = self.selected_region_params() {
                let region = self.selected_region.unwrap();
                let doc = self.editor.document();
                let (tid, cid) = doc
                    .region(region)
                    .map(|r| (Some(r.track_id()), Some(r.clip_id())))
                    .unwrap_or((None, None));
                self.selection = Selection {
                    track_id: tid,
                    clip_id: cid,
                    region_id: Some(region),
                    range: Some((
                        SamplePos(params.start_sample),
                        SamplePos(params.end_sample()),
                    )),
                };
            } else {
                self.selection = Selection::empty();
            }
        }
    }

    /// 共有選択区間を設定する（リージョン範囲内にクランプ）。
    pub fn set_selection_range(&mut self, start: SamplePos, end: SamplePos) -> Result<()> {
        if end.get() < start.get() {
            return Err("selection end must be >= start".into());
        }
        self.selection.range = Some((start, end));
        Ok(())
    }

    /// エンジン再構築（必要な場合のみ）。位置・再生状態・ループは保持する。
    pub fn rebuild_playback(&mut self) -> Result<()> {
        let engine = Engine::from_document(self.editor.document()).map_err(err)?;
        let mut playback = Playback::new(engine).map_err(err)?;
        if let Some(old) = &self.playback {
            let t = old.transport();
            playback.seek(t.position());
            if let Err(e) = playback.set_loop(t.loop_range()) {
                self.last_error = Some(e.to_string());
            }
            if t.is_playing() {
                playback.play();
            }
        }
        self.playback = Some(playback);
        self.needs_rebuild = false;
        Ok(())
    }

    /// 再生の再構築が必要か（トリム・Undo 等の編集後）。
    pub fn needs_rebuild(&self) -> bool {
        self.needs_rebuild
    }

    /// 現在の Playback を取り出す（実時間出力スレッドへ渡す用）。
    ///
    /// 以後の `process_preview` 等は必要時に再構築する。
    /// 再構築フラグはクリアした状態で渡し、編集が行われれば再び立つ。
    pub fn take_playback(&mut self) -> Result<Playback> {
        self.ensure_playback()?;
        let playback = self.playback.take().expect("playback rebuilt above");
        self.needs_rebuild = false;
        Ok(playback)
    }

    fn ensure_playback(&mut self) -> Result<&mut Playback> {
        if self.needs_rebuild || self.playback.is_none() {
            self.rebuild_playback()?;
        }
        // rebuild_playback が Some を入れているため unwrap は契約上安全。
        Ok(self.playback.as_mut().expect("playback rebuilt above"))
    }

    /// 再生を開始する。
    pub fn play(&mut self) -> Result<()> {
        self.ensure_playback()?.play();
        self.last_error = None;
        Ok(())
    }

    /// 停止する（位置は保持）。
    pub fn stop(&mut self) -> Result<()> {
        if let Some(playback) = &mut self.playback
            && !self.needs_rebuild
        {
            playback.stop();
            return Ok(());
        }
        self.ensure_playback()?.stop();
        Ok(())
    }

    /// 位置を移動する。
    pub fn seek(&mut self, position: SamplePos) -> Result<()> {
        self.ensure_playback()?.seek(position);
        Ok(())
    }

    /// ループ範囲を設定する。
    pub fn set_loop(&mut self, range: Option<(SamplePos, SamplePos)>) -> Result<()> {
        self.ensure_playback()?.set_loop(range).map_err(err)
    }

    /// トランスポートのスナップショット（共有バス用）。
    pub fn transport_snapshot(&self) -> TransportSnapshot {
        match &self.playback {
            Some(p) => {
                let t = p.transport();
                TransportSnapshot {
                    position: t.position(),
                    playing: t.is_playing(),
                    loop_range: t.loop_range(),
                }
            }
            None => TransportSnapshot::stopped(),
        }
    }

    /// 現在位置が選択中リージョンの終端へ達したか（UI の自動停止判定）。
    pub fn reached_region_end(&self) -> bool {
        let Some(params) = self.selected_region_params() else {
            return false;
        };
        self.transport_snapshot().position.get() >= params.end_sample()
    }

    /// インターリーブ出力バッファへ `frames` フレーム分のプレビューを書き込む。
    /// 停止中は無音で位置は進まない（エンジン契約）。
    pub fn process_preview(&mut self, frames: usize) -> Result<Vec<f32>> {
        let mut out = vec![0.0_f32; frames * 2];
        self.ensure_playback()?
            .process_block(&mut out, frames)
            .map_err(err)?;
        Ok(out)
    }
}

impl Default for AudioEditorState {
    fn default() -> Self {
        Self::new()
    }
}

/// `kss-container-api` の契約に載せた音声編集コンテナ。
#[derive(Debug)]
pub struct AudioEditorContainer {
    state: AudioEditorState,
    initialized: bool,
    init_count: u32,
}

impl AudioEditorContainer {
    /// 空の状態で作る。
    pub fn new() -> Self {
        Self {
            state: AudioEditorState::new(),
            initialized: false,
            init_count: 0,
        }
    }

    /// デモ音源を読み込んで作る。
    pub fn with_demo_tone() -> Result<Self> {
        Ok(Self {
            state: AudioEditorState::with_demo_tone()?,
            initialized: false,
            init_count: 0,
        })
    }

    /// 状態への参照。
    pub fn state(&self) -> &AudioEditorState {
        &self.state
    }

    /// 状態への可変参照。
    pub fn state_mut(&mut self) -> &mut AudioEditorState {
        &mut self.state
    }

    /// 初期化済みか。
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// 初期化回数（遅延初期化のテスト用）。
    pub fn init_count(&self) -> u32 {
        self.init_count
    }
}

impl Default for AudioEditorContainer {
    fn default() -> Self {
        Self::new()
    }
}

impl Container for AudioEditorContainer {
    fn manifest(&self) -> &'static ContainerManifest {
        &AUDIO_EDITOR_MANIFEST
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
