//! 譜面コンテナのヘッドレス状態（編集・歌詞 IME・再生カーソル・MusicXML・Undo）。
//!
//! すべての譜面編集は `kss-score-model` の [`ScoreCommand`] を
//! [`ScoreEditor`] 経由で適用する。レイアウトは `kss-score-layout` の純 Rust
//! ヘッドレスエンジンに委譲し、GPUI 層（[`crate::canvas`]）は結果を描くだけにする。

use std::any::Any;
use std::path::Path;

use kss_container_api::{
    Container, ContainerManifest, HostContext, SCORE_EDITOR_MANIFEST, TransportSnapshot,
};
use kss_core::{MicroBpm, PPQ, SamplePos, SampleRate, TempoMap, TickPos, TimeSignature};
use kss_score_layout::{LayoutCursor, LayoutOptions, LayoutResult, layout_score};
use kss_score_model::{
    Accidental, Clef, KeyMode, KeySignature, Lyric, Measure, Part, PlaybackEvent, Score,
    ScoreCommand, ScoreEditor, ScoreElementKind, ScoreNote, ScoreNoteId, ScoreNoteInit, Step,
    TimeModification, written_ticks,
};
use kss_score_xml::{ImportReport, import_str, to_musicxml};

/// 譜面コンテナの結果型（表示用文字列エラー）。
pub type Result<T> = std::result::Result<T, String>;

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// 歌詞 IME の編集状態。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricImeState {
    /// 入力対象の音符。
    pub note_id: ScoreNoteId,
    /// 未確定の変換文字列（composition）。
    pub composition: String,
    /// 確定済みの文字列。
    pub committed: String,
}

/// 譜面コンテナのヘッドレス状態。
#[derive(Debug)]
pub struct ScoreEditorState {
    editor: ScoreEditor,
    selected_note: Option<ScoreNoteId>,
    active_staff: u32,
    active_voice: u32,
    cursor_tick: i64,
    input_duration: kss_score_model::NoteType,
    input_dots: u8,
    input_rest: bool,
    input_step: Step,
    input_octave: i32,
    input_accidental: Option<Accidental>,
    lyric: Option<LyricImeState>,
    playback_sample: SamplePos,
    playing: bool,
    layout_options: LayoutOptions,
    layout: LayoutResult,
    last_error: Option<String>,
    import_report: Option<ImportReport>,
}

impl Default for ScoreEditorState {
    fn default() -> Self {
        Self::new_score()
    }
}

impl ScoreEditorState {
    /// 空のピアノ譜（1 パート・2 スタッフ・4 小節・4/4・ハ長調）を一から作る。
    pub fn new_score() -> Self {
        let editor = ScoreEditor::new(build_piano_score("Untitled Score", 4));
        let layout_options = LayoutOptions::default();
        let layout = layout_score(editor.score(), &layout_options);
        Self {
            editor,
            selected_note: None,
            active_staff: 1,
            active_voice: 1,
            cursor_tick: 0,
            input_duration: kss_score_model::NoteType::Quarter,
            input_dots: 0,
            input_rest: false,
            input_step: Step::C,
            input_octave: 4,
            input_accidental: None,
            lyric: None,
            playback_sample: SamplePos::ZERO,
            playing: false,
            layout_options,
            layout,
            last_error: None,
            import_report: None,
        }
    }

    /// 指定タイトル・小節数で新しい譜面を作る。
    pub fn new_score_with(title: impl Into<String>, measures: usize) -> Self {
        let title: String = title.into();
        let editor = ScoreEditor::new(build_piano_score(&title, measures.max(1)));
        let layout_options = LayoutOptions::default();
        let layout = layout_score(editor.score(), &layout_options);
        Self {
            editor,
            selected_note: None,
            active_staff: 1,
            active_voice: 1,
            cursor_tick: 0,
            input_duration: kss_score_model::NoteType::Quarter,
            input_dots: 0,
            input_rest: false,
            input_step: Step::C,
            input_octave: 4,
            input_accidental: None,
            lyric: None,
            playback_sample: SamplePos::ZERO,
            playing: false,
            layout_options,
            layout,
            last_error: None,
            import_report: None,
        }
    }

    /// 譜面ドキュメント。
    pub fn score(&self) -> &Score {
        self.editor.score()
    }

    /// 履歴（Undo/Redo 可否など）。
    pub fn history(&self) -> &kss_score_model::ScoreHistory {
        self.editor.history()
    }

    /// レイアウト結果。
    pub fn layout(&self) -> &LayoutResult {
        &self.layout
    }

    /// レイアウト設定を変更して再レイアウトする。
    pub fn set_layout_options(&mut self, options: LayoutOptions) {
        self.layout_options = options;
        self.rebuild_layout();
    }

    /// 最近のエラー（表示用）。
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// 最近の MusicXML 取込レポート。
    pub fn import_report(&self) -> Option<&ImportReport> {
        self.import_report.as_ref()
    }

    fn rebuild_layout(&mut self) {
        self.layout = layout_score(self.editor.score(), &self.layout_options);
    }

    fn execute(&mut self, cmd: ScoreCommand) -> Result<()> {
        match self.editor.execute(cmd) {
            Ok(()) => {
                self.last_error = None;
                self.rebuild_layout();
                Ok(())
            }
            Err(e) => {
                let msg = err(e);
                self.last_error = Some(msg.clone());
                Err(msg)
            }
        }
    }

    // ---- 選択・入力状態 ----

    pub fn selected_note(&self) -> Option<ScoreNoteId> {
        self.selected_note
    }

    pub fn selected_note_ref(&self) -> Option<&ScoreNote> {
        self.selected_note
            .and_then(|id| self.editor.score().note(id))
    }

    pub fn active_staff(&self) -> u32 {
        self.active_staff
    }

    pub fn set_active_staff(&mut self, staff: u32) {
        if staff >= 1 {
            self.active_staff = staff;
        }
    }

    pub fn active_voice(&self) -> u32 {
        self.active_voice
    }

    pub fn set_active_voice(&mut self, voice: u32) {
        if voice >= 1 {
            self.active_voice = voice;
        }
    }

    pub fn cursor_tick(&self) -> i64 {
        self.cursor_tick
    }

    pub fn set_cursor_tick(&mut self, tick: i64) {
        self.cursor_tick = tick.max(0);
    }

    /// 現在の入力音価（音符タイプ・付点）。
    pub fn input_duration(&self) -> (kss_score_model::NoteType, u8) {
        (self.input_duration, self.input_dots)
    }

    pub fn set_input_duration(&mut self, note_type: kss_score_model::NoteType, dots: u8) {
        self.input_duration = note_type;
        self.input_dots = dots.min(1);
    }

    pub fn input_is_rest(&self) -> bool {
        self.input_rest
    }

    pub fn set_input_rest(&mut self, rest: bool) {
        self.input_rest = rest;
    }

    pub fn input_pitch(&self) -> (Step, i32, Option<Accidental>) {
        (self.input_step, self.input_octave, self.input_accidental)
    }

    pub fn set_input_pitch(&mut self, step: Step, octave: i32, accidental: Option<Accidental>) {
        self.input_step = step;
        self.input_octave = octave;
        self.input_accidental = accidental;
    }

    /// 入力カーソルへ音符／休符を追加し、カーソルを音価分進める。
    pub fn insert_at_cursor(&mut self) -> Result<ScoreNoteId> {
        let (measure_id, offset) = self
            .measure_and_offset_at(self.cursor_tick)
            .ok_or_else(|| "cursor is outside the score".to_string())?;
        let duration = written_ticks(self.input_duration, self.input_dots, None).map_err(err)?;
        let kind = if self.input_rest {
            ScoreElementKind::Rest
        } else {
            ScoreElementKind::Note {
                step: self.input_step,
                alter_centi: alter_centi_for(self.input_step, self.input_accidental),
                octave: self.input_octave,
                accidental: self.input_accidental,
            }
        };
        let note_id = self.editor.score().alloc_note_id();
        let note = ScoreNote::new(
            note_id,
            ScoreNoteInit {
                measure_id: Some(measure_id),
                staff: self.active_staff,
                voice: self.active_voice,
                offset_ticks: offset,
                duration_ticks: duration,
                kind: Some(kind),
                note_type: Some(self.input_duration),
                dots: self.input_dots,
                ..Default::default()
            },
        )
        .map_err(err)?;
        self.execute(ScoreCommand::AddNote(note))?;
        self.selected_note = Some(note_id);
        self.cursor_tick += duration;
        Ok(note_id)
    }

    /// 指定音高を現在の入力音価で入力するショートカット。
    pub fn insert_pitch(
        &mut self,
        step: Step,
        octave: i32,
        accidental: Option<Accidental>,
    ) -> Result<ScoreNoteId> {
        let (prev_step, prev_oct, prev_acc) =
            (self.input_step, self.input_octave, self.input_accidental);
        let prev_rest = self.input_rest;
        self.input_step = step;
        self.input_octave = octave;
        self.input_accidental = accidental;
        self.input_rest = false;
        let res = self.insert_at_cursor();
        self.input_step = prev_step;
        self.input_octave = prev_oct;
        self.input_accidental = prev_acc;
        self.input_rest = prev_rest;
        res
    }

    /// 音符を選択する（存在しない ID はエラー）。
    pub fn select_note(&mut self, id: ScoreNoteId) -> Result<()> {
        if self.editor.score().note(id).is_none() {
            return Err(format!("note {} not found", id.as_u64()));
        }
        self.selected_note = Some(id);
        if let Some(n) = self.editor.score().note(id) {
            self.active_staff = n.staff();
            self.active_voice = n.voice();
            if let Some(m) = self.editor.score().measure(n.measure_id()) {
                let starts: std::collections::BTreeMap<u32, i64> = self
                    .editor
                    .score()
                    .measure_start_ticks()
                    .into_iter()
                    .collect();
                if let Some(start) = starts.get(&m.index()) {
                    self.cursor_tick = start + n.offset_ticks();
                }
            }
        }
        Ok(())
    }

    /// 選択をクリアする。
    pub fn clear_selection(&mut self) {
        self.selected_note = None;
    }

    /// 全音符／休符を ID 順で並べた上で、選択を前後に移動する。
    pub fn select_step(&mut self, delta: i32) -> Result<()> {
        let mut ids: Vec<ScoreNoteId> = self.editor.score().notes().map(|n| n.id()).collect();
        if ids.is_empty() {
            return Err("score has no notes".into());
        }
        ids.sort_by_key(|id| id.as_u64());
        let idx = self
            .selected_note
            .and_then(|cur| ids.iter().position(|id| *id == cur))
            .map(|i| i as i32)
            .unwrap_or(if delta >= 0 { -1 } else { 0 });
        let next = (idx + delta).rem_euclid(ids.len() as i32) as usize;
        self.select_note(ids[next])
    }

    fn update_selected(&mut self, mutate: impl FnOnce(&mut NoteFields)) -> Result<()> {
        let id = self
            .selected_note
            .ok_or_else(|| "no note selected".to_string())?;
        let old = self
            .editor
            .score()
            .note(id)
            .cloned()
            .ok_or_else(|| "selected note no longer exists".to_string())?;
        let mut fields = NoteFields::from_note(&old);
        mutate(&mut fields);
        let updated = fields.build(id).map_err(err)?;
        self.execute(ScoreCommand::UpdateNote(updated))
    }

    /// 選択中音符の音高を変更する。
    pub fn set_selected_pitch(
        &mut self,
        step: Step,
        octave: i32,
        accidental: Option<Accidental>,
    ) -> Result<()> {
        self.update_selected(|f| {
            f.kind = ScoreElementKind::Note {
                step,
                alter_centi: alter_centi_for(step, accidental),
                octave,
                accidental,
            };
        })
    }

    /// 選択中音符の臨時記号を変更する。
    pub fn set_selected_accidental(&mut self, accidental: Option<Accidental>) -> Result<()> {
        self.update_selected(|f| {
            if let ScoreElementKind::Note {
                step,
                octave,
                alter_centi,
                ..
            } = f.kind
            {
                let alt = if accidental.is_some() {
                    alter_centi_for(step, accidental)
                } else {
                    // 明示記号を外す場合は調号相当（簡易的に 0）。
                    let _ = alter_centi;
                    0
                };
                f.kind = ScoreElementKind::Note {
                    step,
                    alter_centi: alt,
                    octave,
                    accidental,
                };
            }
        })
    }

    /// 選択中音符の音価（音符タイプ・付点）を変更する。
    pub fn set_selected_duration(
        &mut self,
        note_type: kss_score_model::NoteType,
        dots: u8,
    ) -> Result<()> {
        let ticks = written_ticks(note_type, dots, None).map_err(err)?;
        self.update_selected(|f| {
            f.note_type = Some(note_type);
            f.dots = dots.min(1);
            f.duration_ticks = ticks;
            f.time_modification = None;
        })
    }

    /// 選択中音符を休符／音符へ切り替える。
    pub fn set_selected_rest(&mut self, rest: bool) -> Result<()> {
        self.update_selected(|f| {
            if rest {
                f.kind = ScoreElementKind::Rest;
            } else if matches!(f.kind, ScoreElementKind::Rest) {
                f.kind = ScoreElementKind::Note {
                    step: Step::C,
                    alter_centi: 0,
                    octave: 4,
                    accidental: None,
                };
            }
        })
    }

    /// 選択中音符を削除する（Undo 可能）。
    pub fn delete_selected(&mut self) -> Result<()> {
        let id = self
            .selected_note
            .ok_or_else(|| "no note selected".to_string())?;
        self.execute(ScoreCommand::RemoveNote(id))?;
        self.selected_note = self.editor.score().notes().map(|n| n.id()).next();
        Ok(())
    }

    /// 選択中音符の歌詞（1 行）を設定する（Undo 可能）。
    pub fn set_selected_lyric(&mut self, text: &str, syllabic: Option<&str>) -> Result<()> {
        let text = text.to_string();
        let syllabic = syllabic.map(|s| s.to_string());
        self.update_selected(|f| {
            f.lyrics = vec![Lyric {
                number: Some("1".into()),
                syllabic,
                text: text.clone(),
            }];
        })
    }

    // ---- 歌詞 IME ----

    /// 選択中（または指定）音符の歌詞入力を開始する。
    pub fn begin_lyric_input(&mut self, note_id: Option<ScoreNoteId>) -> Result<()> {
        let id = note_id
            .or(self.selected_note)
            .ok_or_else(|| "no note selected for lyric input".to_string())?;
        if self.editor.score().note(id).is_none() {
            return Err(format!("note {} not found", id.as_u64()));
        }
        let existing = self
            .editor
            .score()
            .note(id)
            .and_then(|n| n.lyrics().first())
            .map(|l| l.text.clone())
            .unwrap_or_default();
        self.lyric = Some(LyricImeState {
            note_id: id,
            composition: String::new(),
            committed: existing,
        });
        Ok(())
    }

    /// IME の未確定文字列（composition）を更新する。
    pub fn set_lyric_composition(&mut self, text: impl Into<String>) -> Result<()> {
        let state = self
            .lyric
            .as_mut()
            .ok_or_else(|| "lyric input is not active".to_string())?;
        state.composition = text.into();
        Ok(())
    }

    /// IME の変換を確定して composition を committed へ移す。
    pub fn confirm_lyric_composition(&mut self) -> Result<()> {
        let state = self
            .lyric
            .as_mut()
            .ok_or_else(|| "lyric input is not active".to_string())?;
        state.committed.push_str(&state.composition);
        state.composition.clear();
        Ok(())
    }

    /// 歌詞入力を確定し、モデルへコマンドで反映する。
    pub fn commit_lyric_input(&mut self) -> Result<()> {
        let state = self
            .lyric
            .take()
            .ok_or_else(|| "lyric input is not active".to_string())?;
        let mut text = state.committed.clone();
        if !state.composition.is_empty() {
            text.push_str(&state.composition);
        }
        let id = state.note_id;
        self.selected_note = Some(id);
        let text_clone = text.clone();
        let res = self.update_selected(|f| {
            f.lyrics = vec![Lyric {
                number: Some("1".into()),
                syllabic: Some("single".into()),
                text: text_clone.clone(),
            }];
        });
        if res.is_err() {
            self.lyric = Some(state);
        }
        res
    }

    /// 歌詞入力をキャンセルする（モデルは変更しない）。
    pub fn cancel_lyric_input(&mut self) {
        self.lyric = None;
    }

    /// 現在の歌詞 IME 状態。
    pub fn lyric_input(&self) -> Option<&LyricImeState> {
        self.lyric.as_ref()
    }

    // ---- Undo/Redo ----

    pub fn undo(&mut self) -> Result<String> {
        let label = self.editor.undo().map_err(err)?;
        self.after_history_change();
        Ok(label)
    }

    pub fn redo(&mut self) -> Result<String> {
        let label = self.editor.redo().map_err(err)?;
        self.after_history_change();
        Ok(label)
    }

    pub fn can_undo(&self) -> bool {
        self.editor.history().can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.editor.history().can_redo()
    }

    fn after_history_change(&mut self) {
        if let Some(id) = self.selected_note
            && self.editor.score().note(id).is_none()
        {
            self.selected_note = self.editor.score().notes().map(|n| n.id()).next();
        }
        if let Some(lyric) = &self.lyric
            && self.editor.score().note(lyric.note_id).is_none()
        {
            self.lyric = None;
        }
        self.last_error = None;
        self.rebuild_layout();
    }

    // ---- 再生カーソル ----

    /// 再生位置（サンプル）を設定する（ホスト／音声コンテナのトランスポートから同期）。
    pub fn set_playback_sample(&mut self, sample: SamplePos) {
        self.playback_sample = SamplePos(sample.get().max(0));
    }

    /// トランスポートのスナップショットから再生カーソルを同期する。
    pub fn sync_transport(&mut self, transport: TransportSnapshot) {
        self.set_playback_sample(transport.position);
    }

    pub fn playback_sample(&self) -> SamplePos {
        self.playback_sample
    }

    /// 新規譜面へリセットする（選択・履歴・再生位置も初期化）。
    pub fn reset_new_score(&mut self) {
        *self = Self::new_score();
    }

    /// 再生を開始する（スコアの再生カーソル時計を進める）。
    pub fn play(&mut self) {
        if self.playback_sample.get() >= self.total_score_samples() {
            self.playback_sample = SamplePos::ZERO;
        }
        self.playing = true;
    }

    /// 再生を停止する（位置は保持）。
    pub fn stop(&mut self) {
        self.playing = false;
    }

    /// 再生中か。
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    /// スコア全体のサンプル長（テンポマップ基準、最低 1 拍）。
    pub fn total_score_samples(&self) -> i64 {
        let total_tick = self
            .layout
            .measures
            .iter()
            .map(|m| m.tick_end)
            .max()
            .unwrap_or(PPQ * 4);
        self.editor
            .score()
            .tempo_map()
            .ticks_to_samples(TickPos(total_tick))
            .get()
            .max(1)
    }

    /// 再生時計を `frames` サンプル進める。末尾へ達したら停止する。
    pub fn tick_playback(&mut self, frames: usize) -> usize {
        if !self.playing {
            return 0;
        }
        let total = self.total_score_samples();
        let next = self.playback_sample.get().saturating_add(frames as i64);
        self.playback_sample = SamplePos(next.min(total));
        if next >= total {
            self.playing = false;
        }
        frames
    }

    /// トランスポートスナップショット（Score プロファイルの再生カーソル用）。
    pub fn transport_snapshot(&self) -> TransportSnapshot {
        TransportSnapshot {
            position: self.playback_sample,
            playing: self.playing,
            loop_range: None,
        }
    }

    pub fn playback_tick(&self) -> i64 {
        self.editor
            .score()
            .tempo_map()
            .samples_to_ticks(self.playback_sample)
            .get()
    }

    /// 再生カーソルの譜面上の位置（ページ・段・座標）。テンポマップでサンプル→ティック変換。
    pub fn playback_cursor(&self) -> LayoutCursor {
        let tick = self.playback_tick();
        self.layout.cursor_at_tick(tick)
    }

    /// サンプル位置に対応する再生カーソル。
    pub fn cursor_at_sample(&self, sample: SamplePos) -> LayoutCursor {
        self.layout
            .cursor_at_sample(sample.get(), self.editor.score().tempo_map())
    }

    /// 指定サンプルのティックを返す。
    pub fn tick_at_sample(&self, sample: SamplePos) -> i64 {
        self.editor
            .score()
            .tempo_map()
            .samples_to_ticks(sample)
            .get()
    }

    /// 再生イベント列（譜面モデルの再生変換）。
    pub fn playback_events(&self) -> Vec<PlaybackEvent> {
        self.editor.score().playback_events()
    }

    /// 現在のテンポマップ（再生位置変換用）。
    pub fn tempo_map(&self) -> &TempoMap {
        self.editor.score().tempo_map()
    }

    // ---- MusicXML ----

    /// 現在の譜面を MusicXML 文字列へ書き出す。
    pub fn export_musicxml(&self) -> String {
        to_musicxml(self.editor.score())
    }

    /// MusicXML をファイルへ書き出す。
    pub fn export_musicxml_file(&self, path: &Path) -> Result<()> {
        let xml = self.export_musicxml();
        std::fs::write(path, xml).map_err(|e| format!("failed to write {}: {e}", path.display()))
    }

    /// MusicXML 文字列を取り込み、モデル・レイアウト・履歴を作り直す。
    pub fn import_musicxml(&mut self, xml: &str) -> Result<ImportReport> {
        let sr = SampleRate::new(48_000).map_err(err)?;
        let bpm = MicroBpm::from_bpm_f64(120.0).map_err(err)?;
        let (score, report) = import_str(xml, sr, bpm).map_err(err)?;
        self.replace_score(score, report)
    }

    /// MusicXML ファイルを取り込む。
    pub fn import_musicxml_file(&mut self, path: &Path) -> Result<ImportReport> {
        let xml = std::fs::read_to_string(path)
            .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        self.import_musicxml(&xml)
    }

    fn replace_score(&mut self, score: Score, report: ImportReport) -> Result<ImportReport> {
        let sr = SampleRate::new(48_000).map_err(err)?;
        let bpm = MicroBpm::from_bpm_f64(120.0).map_err(err)?;
        let _ = (sr, bpm);
        self.editor = ScoreEditor::new(score);
        self.selected_note = self.editor.score().notes().map(|n| n.id()).next();
        self.lyric = None;
        self.cursor_tick = 0;
        self.playback_sample = SamplePos::ZERO;
        self.playing = false;
        self.import_report = Some(report.clone());
        self.last_error = None;
        self.rebuild_layout();
        Ok(report)
    }

    // ---- ヘルパー ----

    fn measure_and_offset_at(&self, tick: i64) -> Option<(kss_score_model::MeasureId, i64)> {
        let score = self.editor.score();
        let part = score.parts().next()?;
        let measures = score.measures_of_part(part.id());
        let starts: std::collections::BTreeMap<u32, i64> =
            score.measure_start_ticks().into_iter().collect();
        let tick = tick.max(0);
        for (i, m) in measures.iter().enumerate() {
            let start = *starts.get(&m.index()).unwrap_or(&0);
            let dur = score.measure_duration_ticks(m.index());
            let next_start = starts
                .iter()
                .find(|(idx, _)| **idx > m.index())
                .map(|(_, s)| *s);
            let is_last = i + 1 == measures.len();
            if tick >= start && (tick < start + dur || (is_last && next_start.is_none())) {
                return Some((m.id(), tick - start));
            }
        }
        None
    }
}

fn alter_centi_for(_step: Step, accidental: Option<Accidental>) -> i32 {
    match accidental {
        None | Some(Accidental::Natural) => 0,
        Some(Accidental::Sharp) => 100,
        Some(Accidental::Flat) => -100,
        Some(Accidental::DoubleSharp | Accidental::SharpSharp) => 200,
        Some(Accidental::FlatFlat) => -200,
        Some(Accidental::QuarterSharp) => 50,
        Some(Accidental::QuarterFlat) => -50,
        Some(Accidental::ThreeQuartersSharp) => 150,
        Some(Accidental::ThreeQuartersFlat) => -150,
        _ => 100,
    }
}

struct NoteFields {
    measure_id: kss_score_model::MeasureId,
    staff: u32,
    voice: u32,
    offset_ticks: i64,
    duration_ticks: i64,
    is_chord_tone: bool,
    kind: ScoreElementKind,
    note_type: Option<kss_score_model::NoteType>,
    dots: u8,
    time_modification: Option<TimeModification>,
    tuplet_marks: Vec<kss_score_model::TupletMark>,
    tie_start: bool,
    tie_stop: bool,
    beams: Vec<kss_score_model::BeamMark>,
    slurs: Vec<kss_score_model::SlurMark>,
    articulations: Vec<kss_score_model::Articulation>,
    lyrics: Vec<Lyric>,
    stem: Option<kss_score_model::Stem>,
}

impl NoteFields {
    fn from_note(n: &ScoreNote) -> Self {
        Self {
            measure_id: n.measure_id(),
            staff: n.staff(),
            voice: n.voice(),
            offset_ticks: n.offset_ticks(),
            duration_ticks: n.duration_ticks(),
            is_chord_tone: n.is_chord_tone(),
            kind: n.kind(),
            note_type: n.note_type(),
            dots: n.dots(),
            time_modification: n.time_modification(),
            tuplet_marks: n.tuplet_marks().to_vec(),
            tie_start: n.tie_start(),
            tie_stop: n.tie_stop(),
            beams: n.beams().to_vec(),
            slurs: n.slurs().to_vec(),
            articulations: n.articulations().to_vec(),
            lyrics: n.lyrics().to_vec(),
            stem: n.stem(),
        }
    }

    fn build(&self, id: ScoreNoteId) -> kss_score_model::Result<ScoreNote> {
        ScoreNote::new(
            id,
            ScoreNoteInit {
                measure_id: Some(self.measure_id),
                staff: self.staff,
                voice: self.voice,
                offset_ticks: self.offset_ticks,
                duration_ticks: self.duration_ticks,
                is_chord_tone: self.is_chord_tone,
                kind: Some(self.kind),
                note_type: self.note_type,
                dots: self.dots,
                time_modification: self.time_modification,
                tuplet_marks: self.tuplet_marks.clone(),
                tie_start: self.tie_start,
                tie_stop: self.tie_stop,
                beams: self.beams.clone(),
                slurs: self.slurs.clone(),
                articulations: self.articulations.clone(),
                lyrics: self.lyrics.clone(),
                stem: self.stem,
            },
        )
    }
}

/// プロファイル初期化時に作る標準的なピアノ譜（2 スタッフ、4/4、ハ長調）。
fn build_piano_score(title: &str, measure_count: usize) -> Score {
    let sr = SampleRate::new(48_000).expect("48k sample rate");
    let bpm = MicroBpm::from_bpm_f64(120.0).expect("120 bpm");
    let mut score = Score::new(title, sr, bpm);
    let mut ed = ScoreEditor::new(score.clone());
    let part_id = ed.score().alloc_part_id();
    if let Err(e) = ed.execute(ScoreCommand::AddPart(
        Part::new(
            part_id,
            "P1",
            "Piano",
            Some("Pno.".to_string()),
            Some("Piano".to_string()),
            2,
        )
        .expect("valid piano part"),
    )) {
        panic!("failed to build default part: {e}");
    }
    let mut measure_ids = Vec::new();
    for i in 0..measure_count.max(1) {
        let mid = ed.score().alloc_measure_id();
        if let Err(e) = ed.execute(ScoreCommand::AddMeasure(Measure::new(
            mid,
            part_id,
            i as u32,
            (i + 1).to_string(),
            None,
            None,
        ))) {
            panic!("failed to build default measure: {e}");
        }
        measure_ids.push(mid);
    }
    let m0 = measure_ids[0];
    let key = KeySignature {
        fifths: 0,
        mode: Some(KeyMode::Major),
    };
    let time = TimeSignature::DEFAULT;
    let aid1 = ed.score().alloc_attributes_id();
    let attrs1 = kss_score_model::StaffAttributes::new(
        aid1,
        m0,
        1,
        Some(PPQ as u32),
        Some(key.clone()),
        Some(time),
        vec![Clef {
            sign: "G".into(),
            line: Some(2),
            clef_octave_change: 0,
        }],
        Some(2),
    )
    .expect("valid staff 1 attrs");
    if let Err(e) = ed.execute(ScoreCommand::AddAttributes(attrs1)) {
        panic!("failed to build staff 1 attributes: {e}");
    }
    let aid2 = ed.score().alloc_attributes_id();
    let attrs2 = kss_score_model::StaffAttributes::new(
        aid2,
        m0,
        2,
        None,
        None,
        None,
        vec![Clef {
            sign: "F".into(),
            line: Some(4),
            clef_octave_change: 0,
        }],
        None,
    )
    .expect("valid staff 2 attrs");
    if let Err(e) = ed.execute(ScoreCommand::AddAttributes(attrs2)) {
        panic!("failed to build staff 2 attributes: {e}");
    }
    score = ed.score().clone();
    score
}

/// `kss-container-api` の契約に載せた譜面コンテナ。
#[derive(Debug)]
pub struct ScoreEditorContainer {
    state: ScoreEditorState,
    initialized: bool,
    init_count: u32,
    assets_loaded: bool,
}

impl ScoreEditorContainer {
    pub fn new() -> Self {
        Self {
            state: ScoreEditorState::new_score(),
            initialized: false,
            init_count: 0,
            assets_loaded: false,
        }
    }

    pub fn state(&self) -> &ScoreEditorState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut ScoreEditorState {
        &mut self.state
    }

    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    pub fn init_count(&self) -> u32 {
        self.init_count
    }

    /// Bravura 計測表とレイアウト資産がロード済みか（初期化時にのみ true）。
    pub fn assets_loaded(&self) -> bool {
        self.assets_loaded
    }
}

impl Default for ScoreEditorContainer {
    fn default() -> Self {
        Self::new()
    }
}

impl Container for ScoreEditorContainer {
    fn manifest(&self) -> &'static ContainerManifest {
        &SCORE_EDITOR_MANIFEST
    }

    fn init(&mut self, _ctx: &HostContext) -> std::result::Result<(), String> {
        self.initialized = true;
        self.init_count += 1;
        self.assets_loaded = true;
        Ok(())
    }

    fn on_deactivate(&mut self) {
        self.initialized = false;
        self.assets_loaded = false;
    }

    fn dispose(&mut self) {
        self.assets_loaded = false;
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
