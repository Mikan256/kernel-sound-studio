//! 譜面コンテナのヘッドレス状態（編集・歌詞 IME・再生カーソル・MusicXML・Undo）。
//!
//! すべての譜面編集は `kss-score-model` の [`ScoreCommand`] を
//! [`ScoreEditor`] 経由で適用する。レイアウトは `kss-score-layout` の純 Rust
//! ヘッドレスエンジンに委譲し、GPUI 層（[`crate::canvas`]）は結果を描くだけにする。

use std::any::Any;
use std::collections::BTreeSet;
use std::path::Path;

use kss_container_api::{
    Container, ContainerManifest, HostContext, SCORE_EDITOR_MANIFEST, TransportSnapshot,
};
use kss_core::{MicroBpm, PPQ, SamplePos, SampleRate, TempoMap, TickPos, TimeSignature};
use kss_score_layout::{LayoutCursor, LayoutOptions, LayoutResult, layout_score};
use kss_score_model::{
    Accidental, Clef, KeyMode, KeySignature, Lyric, Measure, MeasureId, Part, PartId,
    PlaybackEvent, Score, ScoreCommand, ScoreEditor, ScoreElementKind, ScoreNote, ScoreNoteId,
    ScoreNoteInit, SlurKind, SlurMark, Step, TimeModification, written_ticks,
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
    /// 複数選択（primary を含む）。空選択では空。
    selected_notes: BTreeSet<ScoreNoteId>,
    active_part: Option<PartId>,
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
    playback_dirty: bool,
    layout_options: LayoutOptions,
    layout: LayoutResult,
    /// 表示ページ・スクロール・ズーム（再生カーソル追従を含む）。
    view: crate::viewport::ScoreView,
    /// コピーした音符群（音符, コピー時の絶対ティック）。単一選択時は 1 件。
    clipboard_notes: Vec<(ScoreNote, i64)>,
    /// キーボード音符入力モード（ON のとき文字キーが音符入力になる）。
    note_input_mode: bool,
    last_error: Option<String>,
    import_report: Option<ImportReport>,
}

/// 表示用レイアウト設定: 各段を利用可能幅へ水平 justify する（A Quiet Console）。
fn display_layout_options() -> LayoutOptions {
    LayoutOptions {
        justify_systems: true,
        ..LayoutOptions::default()
    }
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
        let layout_options = display_layout_options();
        let layout = layout_score(editor.score(), &layout_options);
        let active_part = editor.score().parts().next().map(|p| p.id());
        Self {
            editor,
            selected_note: None,
            selected_notes: BTreeSet::new(),
            active_part,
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
            playback_dirty: true,
            layout_options,
            layout,
            view: crate::viewport::ScoreView::default(),
            clipboard_notes: Vec::new(),
            note_input_mode: false,
            last_error: None,
            import_report: None,
        }
    }

    /// 指定タイトル・小節数で新しい譜面を作る。
    pub fn new_score_with(title: impl Into<String>, measures: usize) -> Self {
        let title: String = title.into();
        let editor = ScoreEditor::new(build_piano_score(&title, measures.max(1)));
        let layout_options = display_layout_options();
        let layout = layout_score(editor.score(), &layout_options);
        let active_part = editor.score().parts().next().map(|p| p.id());
        Self {
            editor,
            selected_note: None,
            selected_notes: BTreeSet::new(),
            active_part,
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
            playback_dirty: true,
            layout_options,
            layout,
            view: crate::viewport::ScoreView::default(),
            clipboard_notes: Vec::new(),
            note_input_mode: false,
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

    /// 取込レポートの未対応要素・警告を UI 表示用の行へまとめる。
    /// 未対応要素が無ければ空。
    pub fn import_warning_lines(&self) -> Vec<String> {
        let Some(report) = &self.import_report else {
            return Vec::new();
        };
        let mut lines = Vec::new();
        if !report.unsupported_elements.is_empty() {
            lines.push(format!(
                "未対応要素（取込時に保持されません）: {}",
                report.unsupported_elements.join(", ")
            ));
        }
        for w in &report.warnings {
            lines.push(format!("取込警告: {w}"));
        }
        lines
    }

    /// 取込時に未対応要素または警告があったか。
    pub fn has_import_warnings(&self) -> bool {
        self.import_report
            .as_ref()
            .is_some_and(|r| !r.unsupported_elements.is_empty() || !r.warnings.is_empty())
    }

    fn rebuild_layout(&mut self) {
        self.layout = layout_score(self.editor.score(), &self.layout_options);
        self.view.clamp_to_layout(&self.layout);
    }

    fn execute(&mut self, cmd: ScoreCommand) -> Result<()> {
        match self.editor.execute(cmd) {
            Ok(()) => {
                self.last_error = None;
                self.playback_dirty = true;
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

    /// 先頭の音符 ID（借用を保ったまま値を取り出す用）。
    fn first_note_id(&self) -> Option<ScoreNoteId> {
        self.editor.score().notes().map(|n| n.id()).next()
    }

    /// primary 選択を設定し、複数選択をその 1 件に寄せる。
    fn set_primary_selection(&mut self, id: Option<ScoreNoteId>) {
        self.selected_note = id;
        self.selected_notes.clear();
        if let Some(id) = id {
            self.selected_notes.insert(id);
        }
    }

    /// 複数選択を設定する（primary は最後に渡された有効な音符）。
    fn set_selection(&mut self, ids: &[ScoreNoteId]) {
        self.selected_notes.clear();
        for id in ids {
            if self.editor.score().note(*id).is_some() {
                self.selected_notes.insert(*id);
            }
        }
        self.selected_note = ids
            .iter()
            .copied()
            .find(|id| self.selected_notes.contains(id));
        if self.selected_note.is_none() {
            self.selected_note = self.selected_notes.iter().next().copied();
        }
    }

    /// 存在しなくなった選択を取り除く（primary が消えたら残りの先頭へ）。
    fn prune_selection(&mut self) {
        let score = self.editor.score();
        self.selected_notes.retain(|id| score.note(*id).is_some());
        if self
            .selected_note
            .is_none_or(|id| self.editor.score().note(id).is_none())
        {
            self.selected_note = self.selected_notes.iter().next().copied();
            if self.selected_note.is_none() {
                self.selected_notes.clear();
            }
        } else if let Some(id) = self.selected_note {
            self.selected_notes.insert(id);
        }
    }

    /// 現在の複数選択（ID 順）。
    pub fn selected_notes(&self) -> Vec<ScoreNoteId> {
        self.selected_notes.iter().copied().collect()
    }

    /// 指定音符が選択中か。
    pub fn is_selected(&self, id: ScoreNoteId) -> bool {
        self.selected_notes.contains(&id) || self.selected_note == Some(id)
    }

    /// キーボード音符入力モードか。
    pub fn note_input_mode(&self) -> bool {
        self.note_input_mode
    }

    /// キーボード音符入力モードを設定する。
    pub fn set_note_input_mode(&mut self, on: bool) {
        self.note_input_mode = on;
    }

    /// 音符入力モードを切り替える。新しい状態を返す。
    pub fn toggle_note_input_mode(&mut self) -> bool {
        self.note_input_mode = !self.note_input_mode;
        self.note_input_mode
    }

    /// 現在の入力対象パート（無ければ先頭パート）。
    pub fn active_part(&self) -> Option<PartId> {
        let score = self.editor.score();
        self.active_part
            .filter(|id| score.part(*id).is_some())
            .or_else(|| score.parts().next().map(|p| p.id()))
    }

    /// 現在の入力対象パート（存在しなければエラー）。
    pub fn active_part_id(&self) -> Result<PartId> {
        self.active_part()
            .ok_or_else(|| "score has no part".to_string())
    }

    /// 入力対象パートを切り替える（存在しないパートはエラー）。
    /// スタッフ番号が新しいパートの範囲を超える場合は 1 に戻す。
    pub fn set_active_part(&mut self, part_id: PartId) -> Result<()> {
        let Some(part) = self.editor.score().part(part_id).cloned() else {
            return Err(format!("part {} not found", part_id.as_u64()));
        };
        self.active_part = Some(part_id);
        if self.active_staff > part.staff_count() {
            self.active_staff = 1;
        }
        Ok(())
    }

    /// パート一覧を上下に移動して選択する（Part モードの ↑/↓）。
    /// 端ではクランプし、変更後のパート順 index を返す。
    pub fn select_adjacent_part(&mut self, delta: i32) -> Result<Option<usize>> {
        let parts: Vec<PartId> = self.editor.score().parts().map(|p| p.id()).collect();
        if parts.is_empty() {
            return Ok(None);
        }
        let current = self
            .active_part()
            .and_then(|id| parts.iter().position(|p| *p == id))
            .unwrap_or(0);
        let next = (current as i32 + delta).clamp(0, parts.len() as i32 - 1) as usize;
        self.set_active_part(parts[next])?;
        Ok(Some(next))
    }

    /// パートのスタッフ数を返す。
    pub fn part_staff_count(&self, part_id: PartId) -> Option<u32> {
        self.editor.score().part(part_id).map(|p| p.staff_count())
    }

    // ---- パートの追加・削除・名称変更 ----

    fn unique_xml_id(&self) -> String {
        let used: std::collections::BTreeSet<&str> =
            self.editor.score().parts().map(|p| p.xml_id()).collect();
        let mut n = self.editor.score().part_count() + 1;
        loop {
            let candidate = format!("P{n}");
            if !used.contains(candidate.as_str()) {
                return candidate;
            }
            n += 1;
        }
    }

    fn clef_for_new_part_staff(staff: u32) -> Clef {
        if staff == 1 {
            Clef {
                sign: "G".into(),
                line: Some(2),
                clef_octave_change: 0,
            }
        } else {
            Clef {
                sign: "F".into(),
                line: Some(4),
                clef_octave_change: 0,
            }
        }
    }

    /// 新しいパートを追加する。既存の小節構成（index・番号）に合わせて
    /// 小節とスタッフ属性（パート別スタッフ数）を作成し、入力対象を新パートへ移す。
    pub fn add_part(
        &mut self,
        name: &str,
        abbreviation: Option<&str>,
        staff_count: u32,
    ) -> Result<PartId> {
        if staff_count == 0 {
            return Err("staff_count must be positive".into());
        }
        let xml_id = self.unique_xml_id();
        let part_id = self.editor.score().alloc_part_id();
        let part = Part::new(
            part_id,
            xml_id,
            name,
            abbreviation.map(str::to_string),
            Some(name.to_string()),
            staff_count,
        )
        .map_err(err)?;

        // 既存の小節構成を控える（削除途中でも整合するよう最初のパート基準）。
        let existing: Vec<(u32, String)> = self
            .editor
            .score()
            .parts()
            .next()
            .map(|p| {
                self.editor
                    .score()
                    .measures_of_part(p.id())
                    .into_iter()
                    .map(|m| (m.index(), m.number().to_string()))
                    .collect()
            })
            .unwrap_or_default();
        let default_key =
            self.editor
                .score()
                .key_signature_at_index(0, 1)
                .unwrap_or(KeySignature {
                    fifths: 0,
                    mode: Some(KeyMode::Major),
                });
        let default_time = self
            .editor
            .score()
            .time_signature_at_index(0)
            .unwrap_or(TimeSignature::DEFAULT);

        let mut cmds = vec![ScoreCommand::AddPart(part)];
        let mut first_measure = None;
        for (index, number) in existing {
            let mid = self.editor.score().alloc_measure_id();
            let measure = Measure::new(mid, part_id, index, number, None, None);
            cmds.push(ScoreCommand::AddMeasure(measure));
            if first_measure.is_none() {
                first_measure = Some(mid);
            }
        }
        if let Some(mid) = first_measure {
            let aid = self.editor.score().alloc_attributes_id();
            let staves_decl = if staff_count > 1 {
                Some(staff_count)
            } else {
                None
            };
            let attrs = kss_score_model::StaffAttributes::new(
                aid,
                mid,
                1,
                Some(PPQ as u32),
                Some(default_key),
                Some(default_time),
                vec![Self::clef_for_new_part_staff(1)],
                staves_decl,
            )
            .map_err(err)?;
            cmds.push(ScoreCommand::AddAttributes(attrs));
            for staff in 2..=staff_count {
                let aid = self.editor.score().alloc_attributes_id();
                let attrs = kss_score_model::StaffAttributes::new(
                    aid,
                    mid,
                    staff,
                    None,
                    None,
                    None,
                    vec![Self::clef_for_new_part_staff(staff)],
                    None,
                )
                .map_err(err)?;
                cmds.push(ScoreCommand::AddAttributes(attrs));
            }
        }
        self.execute(ScoreCommand::Batch(cmds))?;
        self.active_part = Some(part_id);
        self.active_staff = 1;
        Ok(part_id)
    }

    /// パートを削除する（所属小節・音符・指示・属性も級聯削除、Undo 可能）。
    /// 最後の 1 パートは削除できない。
    pub fn remove_part(&mut self, part_id: PartId) -> Result<()> {
        if self.editor.score().part(part_id).is_none() {
            return Err(format!("part {} not found", part_id.as_u64()));
        }
        if self.editor.score().part_count() <= 1 {
            return Err("cannot remove the only part".into());
        }
        self.execute(ScoreCommand::RemovePart(part_id))?;
        if self.active_part == Some(part_id) {
            self.active_part = self.editor.score().parts().next().map(|p| p.id());
            self.active_staff = 1;
        }
        self.prune_selection();
        Ok(())
    }

    /// パート名と略称を変更する（Undo 可能）。
    pub fn rename_part(
        &mut self,
        part_id: PartId,
        name: impl Into<String>,
        abbreviation: Option<String>,
    ) -> Result<()> {
        let old = self
            .editor
            .score()
            .part(part_id)
            .cloned()
            .ok_or_else(|| format!("part {} not found", part_id.as_u64()))?;
        let updated = Part::new(
            old.id(),
            old.xml_id().to_string(),
            name,
            abbreviation,
            old.instrument_name().map(str::to_string),
            old.staff_count(),
        )
        .map_err(err)?;
        self.execute(ScoreCommand::UpdatePart(updated))
    }

    /// パート名だけを変更する。
    pub fn set_part_name(&mut self, part_id: PartId, name: impl Into<String>) -> Result<()> {
        let old = self
            .editor
            .score()
            .part(part_id)
            .cloned()
            .ok_or_else(|| format!("part {} not found", part_id.as_u64()))?;
        let abbr = old.abbreviation().map(str::to_string);
        self.rename_part(part_id, name, abbr)
    }

    /// パート略称だけを変更する（None で削除）。
    pub fn set_part_abbreviation(
        &mut self,
        part_id: PartId,
        abbreviation: Option<&str>,
    ) -> Result<()> {
        let old = self
            .editor
            .score()
            .part(part_id)
            .cloned()
            .ok_or_else(|| format!("part {} not found", part_id.as_u64()))?;
        let name = old.name().to_string();
        self.rename_part(part_id, name, abbreviation.map(str::to_string))
    }

    /// パートを指定位置へ移動する（Undo 可能）。範囲外はクランプ。移動しなければ何もしない。
    pub fn move_part(&mut self, part_id: PartId, new_index: usize) -> Result<bool> {
        let mut order: Vec<PartId> = self.editor.score().part_order().to_vec();
        let Some(pos) = order.iter().position(|p| *p == part_id) else {
            return Err(format!("part {} not found", part_id.as_u64()));
        };
        let target = new_index.min(order.len().saturating_sub(1));
        if pos == target {
            return Ok(false);
        }
        order.remove(pos);
        order.insert(target, part_id);
        self.execute(ScoreCommand::ReorderParts(order))?;
        Ok(true)
    }

    /// パートを 1 つ上（前）へ移動する。
    pub fn move_part_up(&mut self, part_id: PartId) -> Result<bool> {
        let order = self.editor.score().part_order().to_vec();
        let Some(pos) = order.iter().position(|p| *p == part_id) else {
            return Err(format!("part {} not found", part_id.as_u64()));
        };
        if pos == 0 {
            return Ok(false);
        }
        self.move_part(part_id, pos - 1)
    }

    /// パートを 1 つ下（後）へ移動する。
    pub fn move_part_down(&mut self, part_id: PartId) -> Result<bool> {
        let order = self.editor.score().part_order().to_vec();
        let Some(pos) = order.iter().position(|p| *p == part_id) else {
            return Err(format!("part {} not found", part_id.as_u64()));
        };
        if pos + 1 >= order.len() {
            return Ok(false);
        }
        self.move_part(part_id, pos + 1)
    }

    /// アクティブパートを上へ移動する。
    pub fn move_active_part_up(&mut self) -> Result<bool> {
        let id = self.active_part_id()?;
        self.move_part_up(id)
    }

    /// アクティブパートを下へ移動する。
    pub fn move_active_part_down(&mut self) -> Result<bool> {
        let id = self.active_part_id()?;
        self.move_part_down(id)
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
        let part_id = self.active_part_id()?;
        if let Some(part) = self.editor.score().part(part_id)
            && self.active_staff > part.staff_count()
        {
            return Err(format!(
                "staff {} is outside part {} ({} staves)",
                self.active_staff,
                part_id.as_u64(),
                part.staff_count()
            ));
        }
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
        self.set_primary_selection(Some(note_id));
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

    /// キーボードアクションを適用する。処理したら true。
    /// 歌詞 IME 中は一切処理せず false（IME と衝突させない）。
    /// 音符挿入系（音名・休符）は音符入力モード ON のときだけ有効。
    pub fn apply_key_action(&mut self, action: crate::key_input::ScoreKeyAction) -> Result<bool> {
        use crate::key_input::ScoreKeyAction as A;
        if self.lyric.is_some() {
            return Ok(false);
        }
        match action {
            A::EnterNoteInput => {
                self.note_input_mode = true;
                Ok(true)
            }
            A::ExitNoteInput => {
                self.note_input_mode = false;
                Ok(true)
            }
            A::InsertStep { step, accidental } => {
                if !self.note_input_mode {
                    return Ok(false);
                }
                let acc = accidental.unwrap_or(self.input_accidental);
                let octave = self.input_octave;
                self.insert_pitch(step, octave, acc)?;
                Ok(true)
            }
            A::InsertRest => {
                if !self.note_input_mode {
                    return Ok(false);
                }
                self.set_input_rest(true);
                let res = self.insert_at_cursor();
                self.set_input_rest(false);
                res?;
                Ok(true)
            }
            A::SetDuration(note_type) => {
                let dots = self.input_dots;
                self.set_input_duration(note_type, dots);
                Ok(true)
            }
            A::ToggleDot => {
                let next = if self.input_dots == 0 { 1 } else { 0 };
                self.input_dots = next;
                Ok(true)
            }
            A::ShiftOctave(delta) => {
                self.input_octave = (self.input_octave + delta).clamp(0, 8);
                Ok(true)
            }
            A::ToggleTie => {
                self.toggle_tie_selected()?;
                Ok(true)
            }
            A::ToggleSlur => {
                self.toggle_slur_selected()?;
                Ok(true)
            }
            A::PitchStep(delta) => {
                self.nudge_selected_pitch_steps(delta)?;
                Ok(true)
            }
            A::PitchSemitone(delta) => {
                self.transpose_selected_semitones(delta)?;
                Ok(true)
            }
            A::SelectStep(delta) => {
                self.select_step(delta)?;
                Ok(true)
            }
        }
    }

    /// GPUI のキー文字列＋修飾キーから音符入力キー操作を処理する。
    /// 歌詞 IME 中・対象外のキーでは false を返し、何もしない。
    pub fn handle_score_key(
        &mut self,
        key: &str,
        modifiers: crate::key_input::KeyModifiers,
    ) -> Result<bool> {
        if self.lyric.is_some() {
            return Ok(false);
        }
        let Some(action) = crate::key_input::map_score_key(key, modifiers) else {
            return Ok(false);
        };
        self.apply_key_action(action)
    }

    /// 音符を選択する（存在しない ID はエラー）。
    pub fn select_note(&mut self, id: ScoreNoteId) -> Result<()> {
        if self.editor.score().note(id).is_none() {
            return Err(format!("note {} not found", id.as_u64()));
        }
        self.set_primary_selection(Some(id));
        if let Some(n) = self.editor.score().note(id) {
            self.active_staff = n.staff();
            self.active_voice = n.voice();
            if let Some(m) = self.editor.score().measure(n.measure_id()) {
                self.active_part = Some(m.part_id());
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
        self.set_primary_selection(None);
    }

    /// 指定音符を選択へ追加する（Shift+クリック相当）。
    /// primary は追加した音符になる。選択済みの音符は primary のみ移す。
    pub fn add_to_selection(&mut self, id: ScoreNoteId) -> Result<()> {
        if self.editor.score().note(id).is_none() {
            return Err(format!("note {} not found", id.as_u64()));
        }
        self.selected_notes.insert(id);
        self.selected_note = Some(id);
        Ok(())
    }

    /// 指定音符の選択を切り替える（Shift+クリック相当、選択中なら外す）。
    pub fn toggle_selection(&mut self, id: ScoreNoteId) -> Result<()> {
        if self.editor.score().note(id).is_none() {
            return Err(format!("note {} not found", id.as_u64()));
        }
        if self.selected_notes.contains(&id) {
            self.selected_notes.remove(&id);
            if self.selected_note == Some(id) {
                self.selected_note = self.selected_notes.iter().next().copied();
            }
        } else {
            self.selected_notes.insert(id);
            self.selected_note = Some(id);
        }
        Ok(())
    }

    /// ページ矩形内の音符を選択する（矩形選択）。選択された音符 ID を返す。
    pub fn select_notes_in_page_rect(
        &mut self,
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
    ) -> Vec<ScoreNoteId> {
        let ids =
            crate::viewport::hit_test_notes_in_rect(&self.layout, self.view.page, x1, y1, x2, y2);
        self.set_selection(&ids);
        ids
    }

    /// primary と指定音符の間（譜面順）にある音符を選択する（Shift+クリック範囲相当）。
    pub fn select_range_to(&mut self, id: ScoreNoteId) -> Result<Vec<ScoreNoteId>> {
        let anchor = self
            .selected_note
            .ok_or_else(|| "no note selected".to_string())?;
        let mut ids: Vec<ScoreNoteId> = self.editor.score().notes().map(|n| n.id()).collect();
        ids.sort_by_key(|n| n.as_u64());
        let a = ids
            .iter()
            .position(|n| *n == anchor)
            .ok_or_else(|| "anchor note no longer exists".to_string())?;
        let b = ids
            .iter()
            .position(|n| *n == id)
            .ok_or_else(|| format!("note {} not found", id.as_u64()))?;
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        let range: Vec<ScoreNoteId> = ids[lo..=hi].to_vec();
        self.set_selection(&range);
        Ok(range)
    }

    /// ページ座標をクリックしたものとして扱う。`extend` 時は Shift+クリック相当の
    /// 複数選択（選択中をトグル）にする。
    pub fn select_at_page_point_extended(
        &mut self,
        page_x: f64,
        page_y: f64,
        extend: bool,
    ) -> Result<Option<ScoreNoteId>> {
        let hit = self.note_at_page_point(page_x, page_y);
        match hit {
            Some(id) if extend => {
                self.toggle_selection(id)?;
                Ok(Some(id))
            }
            Some(id) => {
                self.select_note(id)?;
                Ok(Some(id))
            }
            None => self.select_at_page_point(page_x, page_y),
        }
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

    /// 音符の絶対ティック（小節開始＋オフセット）。
    fn absolute_tick(&self, note: &ScoreNote) -> Option<i64> {
        let measure = self.editor.score().measure(note.measure_id())?;
        let starts: std::collections::BTreeMap<u32, i64> = self
            .editor
            .score()
            .measure_start_ticks()
            .into_iter()
            .collect();
        starts
            .get(&measure.index())
            .map(|s| s + note.offset_ticks())
    }

    /// 複数音符を 1 回の Undo/Redo 単位（Batch）で更新する。
    /// 変更が無い音符は含めない。全て無ければ何もしない。
    fn update_notes<F>(&mut self, ids: &[ScoreNoteId], mut mutate: F) -> Result<bool>
    where
        F: FnMut(&ScoreNote, &mut NoteFields),
    {
        let mut cmds = Vec::new();
        for id in ids {
            let Some(old) = self.editor.score().note(*id).cloned() else {
                continue;
            };
            let mut fields = NoteFields::from_note(&old);
            let before = fields.clone();
            mutate(&old, &mut fields);
            if fields == before {
                continue;
            }
            let updated = fields.build(*id).map_err(err)?;
            cmds.push(ScoreCommand::UpdateNote(updated));
        }
        if cmds.is_empty() {
            return Ok(false);
        }
        self.execute(ScoreCommand::Batch(cmds))?;
        Ok(true)
    }

    /// 選択中の全音符（複数選択。無ければ primary のみ）に対して処理する IDs。
    fn effective_selection(&self) -> Vec<ScoreNoteId> {
        if self.selected_notes.is_empty() {
            self.selected_note.into_iter().collect()
        } else {
            self.selected_notes.iter().copied().collect()
        }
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

    /// 選択中の音符群を段階（音名）単位で上下へ動かす（臨時記号は保持）。
    /// MIDI 21..=108（ピアノ範囲）の外へ出る音符はその場に残す。
    /// 1 回の呼び出しは 1 回の Undo/Redo 単位。移動したら true。
    pub fn nudge_selected_pitch_steps(&mut self, delta_steps: i32) -> Result<bool> {
        if delta_steps == 0 || self.effective_selection().is_empty() {
            return Ok(false);
        }
        let ids = self.effective_selection();
        self.update_notes(&ids, |old, f| {
            if let ScoreElementKind::Note {
                step,
                alter_centi,
                octave,
                accidental,
            } = old.kind()
            {
                let (nstep, noct) = shift_step(step, octave, delta_steps);
                let cand = ScoreElementKind::Note {
                    step: nstep,
                    alter_centi,
                    octave: noct,
                    accidental,
                };
                if let Some(midi) = cand.midi_pitch()
                    && (21..=108).contains(&midi)
                {
                    f.kind = cand;
                    // 音高が変わるタイは意味を保てないため外す。
                    f.tie_start = false;
                    f.tie_stop = false;
                }
            }
        })
    }

    /// 選択中の音符群を半音単位で移調する（シャープ綴りへ正規化）。
    /// MIDI 21..=108 の外へ出る音符はその場に残す。
    pub fn transpose_selected_semitones(&mut self, delta: i32) -> Result<bool> {
        if delta == 0 || self.effective_selection().is_empty() {
            return Ok(false);
        }
        let ids = self.effective_selection();
        self.update_notes(&ids, |old, f| {
            if let Some(midi) = old.kind().midi_pitch() {
                let next = midi + delta;
                if (21..=108).contains(&next) {
                    let (step, octave, acc) = spell_sharp(next);
                    f.kind = ScoreElementKind::Note {
                        step,
                        alter_centi: alter_centi_for(step, acc),
                        octave,
                        accidental: acc,
                    };
                    f.tie_start = false;
                    f.tie_stop = false;
                }
            }
        })
    }

    /// primary 音符をページ座標 y へ縦ドラッグし、音高（段階）を追随させる。
    /// 五線の半間隔（staff_space/2）で段階換算し、選択中の全音符へ同じ段階を適用する。
    /// （マウス移動イベントごとに呼ぶ増分API。1 回の呼び出しが 1 Undo 単位。）
    pub fn drag_selected_to_page_y(&mut self, page_y: f64) -> Result<bool> {
        let id = self
            .selected_note
            .ok_or_else(|| "no note selected".to_string())?;
        let Some(anchor) = self
            .layout
            .notes
            .iter()
            .find(|n| n.note_id == id && n.page == self.view.page)
        else {
            return Err("selected note is not laid out on the current page".into());
        };
        let half = (self.layout.options.staff_space * 0.5).max(0.1);
        let steps = ((anchor.y - page_y) / half).round() as i32;
        self.nudge_selected_pitch_steps(steps)
    }

    /// primary 音符のタイを切り替える。ON にした場合は同一小節・スタッフ・声部で
    /// 終端に続く同一 MIDI 音高の音符へ tie_stop を付け、1 回の Undo 単位にする。
    pub fn toggle_tie_selected(&mut self) -> Result<bool> {
        let id = self
            .selected_note
            .ok_or_else(|| "no note selected".to_string())?;
        let note = self
            .editor
            .score()
            .note(id)
            .cloned()
            .ok_or_else(|| "selected note no longer exists".to_string())?;
        if note.is_rest() {
            return Err("cannot tie a rest".into());
        }
        let turning_on = !note.tie_start();
        let mut updates: Vec<ScoreNoteId> = vec![id];
        let mut succ: Option<ScoreNoteId> = None;
        if turning_on {
            // 同一小節に限らず、終端の絶対ティックに続く同一音高の音符（小節跨ぎ可）を探す。
            let end_abs = self.absolute_tick(&note).map(|a| a + note.duration_ticks());
            let part_id = self
                .editor
                .score()
                .measure(note.measure_id())
                .map(|m| m.part_id());
            succ = self
                .editor
                .score()
                .notes()
                .find(|n| {
                    n.id() != id
                        && !n.is_chord_tone()
                        && n.staff() == note.staff()
                        && n.voice() == note.voice()
                        && n.midi_pitch() == note.midi_pitch()
                        && self
                            .editor
                            .score()
                            .measure(n.measure_id())
                            .map(|m| m.part_id())
                            == part_id
                        && Some(self.absolute_tick(n).unwrap_or(i64::MIN)) == end_abs
                })
                .map(|n| n.id());
            if let Some(s) = succ {
                updates.push(s);
            }
        }
        let changed = self.update_notes(&updates, |old, f| {
            if old.id() == id {
                f.tie_start = turning_on;
            }
            if Some(old.id()) == succ {
                f.tie_stop = turning_on;
            }
        })?;
        Ok(changed)
    }

    /// 選択範囲の最初と最後の音符にスラー開始／終了を付け外しする（1 Undo 単位）。
    /// 既に両方に付けられていれば外す。音符が 1 件でも開始・終了を付ける。
    pub fn toggle_slur_selected(&mut self) -> Result<bool> {
        let mut ids = self.effective_selection();
        if ids.is_empty() {
            return Err("no note selected".into());
        }
        // 譜面順（絶対ティック→ID）へ並べる。
        let mut keyed: Vec<(i64, ScoreNoteId)> = Vec::new();
        for id in &ids {
            let n = self
                .editor
                .score()
                .note(*id)
                .ok_or_else(|| "selected note no longer exists".to_string())?;
            keyed.push((self.absolute_tick(n).unwrap_or(0), *id));
        }
        keyed.sort();
        ids = keyed.into_iter().map(|(_, id)| id).collect();
        let first = ids[0];
        let last = *ids.last().unwrap();
        let first_slurs = self.editor.score().note(first).unwrap().slurs().to_vec();
        let has_start = first_slurs
            .iter()
            .any(|s| s.kind == SlurKind::Start && s.number == 1);
        let turning_on = !has_start;
        let mut targets = vec![first];
        if last != first {
            targets.push(last);
        }
        self.update_notes(&targets, |old, f| {
            f.slurs.retain(|s| s.number != 1);
            if old.id() == first && turning_on {
                f.slurs.push(SlurMark {
                    number: 1,
                    kind: SlurKind::Start,
                });
            }
            if old.id() == last && turning_on {
                f.slurs.push(SlurMark {
                    number: 1,
                    kind: SlurKind::Stop,
                });
            }
        })
    }

    /// 選択中音符（複数選択時は全件）を削除する（Undo 可能）。
    pub fn delete_selected(&mut self) -> Result<()> {
        self.delete_selected_notes()?;
        Ok(())
    }

    /// 選択中の全音符を 1 回の Undo 単位で削除し、削除件数を返す。
    pub fn delete_selected_notes(&mut self) -> Result<usize> {
        let ids = self.effective_selection();
        if ids.is_empty() {
            return Err("no note selected".into());
        }
        let cmds: Vec<ScoreCommand> = ids.iter().map(|id| ScoreCommand::RemoveNote(*id)).collect();
        self.execute(ScoreCommand::Batch(cmds))?;
        {
            let first = self.first_note_id();
            self.set_primary_selection(first);
        }
        Ok(ids.len())
    }

    // ---- 表示（ページ・スクロール・ズーム・再生追従） ----

    /// 現在の表示状態（ページ・スクロール・ズーム）。
    pub fn view(&self) -> &crate::viewport::ScoreView {
        &self.view
    }

    /// 表示ページを設定する（範囲外はクランプ、スクロールはリセット）。
    pub fn set_view_page(&mut self, page: usize) {
        self.view.set_page(&self.layout, page);
    }

    /// 次のページを表示する（末尾で停止）。現在のページを返す。
    pub fn next_page(&mut self) -> usize {
        self.view.next_page(&self.layout)
    }

    /// 前のページを表示する（先頭で停止）。現在のページを返す。
    pub fn prev_page(&mut self) -> usize {
        self.view.prev_page(&self.layout)
    }

    /// 論理座標でスクロールする（横・縦ともページ範囲へクランプ）。
    pub fn scroll_view_by(&mut self, dx: f64, dy: f64) {
        self.view.scroll_by(&self.layout, dx, dy);
    }

    /// ズーム倍率（フィット比）を設定する。
    pub fn set_view_zoom(&mut self, zoom: f64) {
        self.view.set_zoom(zoom);
    }

    /// ズームを相対倍率で変更する。
    pub fn zoom_view_by(&mut self, factor: f64) {
        self.view.zoom_by(factor);
    }

    /// 再生カーソルが見えるよう表示ページ・スクロールを追従させる。
    pub fn follow_playback_cursor(&mut self) {
        let cursor = self.playback_cursor();
        let zoom = self.view.zoom.max(0.05);
        let visible_w = self.layout.options.page_width / zoom;
        let visible_h = self.layout.options.page_height / zoom;
        self.view.ensure_cursor_visible(
            &self.layout,
            cursor.page,
            cursor.x,
            cursor.y,
            visible_w,
            visible_h,
        );
    }

    // ---- マウスヒットテスト・ドラッグ（横移動） ----

    /// ページ座標上の音符（ヒットテスト）。無ければ None。
    pub fn note_at_page_point(&self, page_x: f64, page_y: f64) -> Option<ScoreNoteId> {
        crate::viewport::hit_test_note(&self.layout, self.view.page, page_x, page_y)
    }

    /// ページ座標をクリックしたものとして扱う。音符があれば選択し、
    /// 無ければ選択を外し、入力カーソルをその位置へ移す。
    pub fn select_at_page_point(
        &mut self,
        page_x: f64,
        page_y: f64,
    ) -> Result<Option<ScoreNoteId>> {
        if let Some(id) = self.note_at_page_point(page_x, page_y) {
            self.select_note(id)?;
            return Ok(Some(id));
        }
        self.set_primary_selection(None);
        if let Some(measure) =
            crate::viewport::hit_test_measure(&self.layout, self.view.page, page_x, page_y).cloned()
        {
            self.cursor_tick = crate::viewport::tick_at_measure_x(&measure, page_x);
            self.view.set_page(&self.layout, measure.page);
        }
        Ok(None)
    }

    fn clamp_offset(&self, note: &ScoreNote, desired: i64) -> i64 {
        let mut v = desired.max(0);
        if let Some(measure) = self.editor.score().measure(note.measure_id())
            && let Some(ts) = self.editor.score().time_signature_at_index(measure.index())
        {
            let max = (ts.ticks_per_bar() - note.duration_ticks()).max(0);
            v = v.min(max);
        }
        v
    }

    /// ドラッグ: 選択中音符をページ座標 x へ横移動する（16分グリッドへスナップ、
    /// 小節内オフセットとして Undo 可能に適用）。移動したら true。
    pub fn drag_selected_to_page_x(&mut self, page_x: f64) -> Result<bool> {
        let id = self
            .selected_note
            .ok_or_else(|| "no note selected".to_string())?;
        let (measure_id, measure_index) = {
            let note = self
                .editor
                .score()
                .note(id)
                .cloned()
                .ok_or_else(|| "selected note no longer exists".to_string())?;
            let measure = self
                .editor
                .score()
                .measure(note.measure_id())
                .cloned()
                .ok_or_else(|| "selected note's measure no longer exists".to_string())?;
            (measure.id(), measure.index())
        };
        let Some(measure_layout) = self
            .layout
            .measures
            .iter()
            .find(|m| m.id == measure_id)
            .cloned()
        else {
            return Err("selected note is not laid out".into());
        };
        let starts: std::collections::BTreeMap<u32, i64> = self
            .editor
            .score()
            .measure_start_ticks()
            .into_iter()
            .collect();
        let start = starts.get(&measure_index).copied().unwrap_or(0);
        let abs_tick = crate::viewport::tick_at_measure_x(&measure_layout, page_x);
        let snapped = crate::viewport::snap_tick(abs_tick - start, PPQ / 4);
        // primary の移動量を複数選択の全音符へ適用する（単一選択時は従来通り）。
        let current = self
            .editor
            .score()
            .note(id)
            .map(|n| n.offset_ticks())
            .unwrap_or(0);
        let delta = snapped - current;
        if delta == 0 {
            return Ok(false);
        }
        self.nudge_selected_offset(delta)
    }

    /// 選択中の全音符をティック分だけ横移動する（Undo 可能、複数選択時は一括）。
    pub fn nudge_selected_offset(&mut self, delta_ticks: i64) -> Result<bool> {
        let ids = self.effective_selection();
        if ids.is_empty() {
            return Err("no note selected".into());
        }
        let score = self.editor.score().clone();
        let mut targets: std::collections::BTreeMap<ScoreNoteId, i64> =
            std::collections::BTreeMap::new();
        for id in &ids {
            let note = score
                .note(*id)
                .ok_or_else(|| "selected note no longer exists".to_string())?;
            targets.insert(*id, note.offset_ticks() + delta_ticks);
        }
        // clamp_offset は &self（現在のスコア）を参照するため、各音符ごとに求める。
        let mut clamped: std::collections::BTreeMap<ScoreNoteId, i64> =
            std::collections::BTreeMap::new();
        for (id, desired) in &targets {
            let note = self.editor.score().note(*id).unwrap();
            clamped.insert(*id, self.clamp_offset(note, *desired));
        }
        self.update_notes(&ids, |old, f| {
            if let Some(t) = clamped.get(&old.id()) {
                f.offset_ticks = *t;
            }
        })
    }

    // ---- コピー／ペースト（複数音符可） ----

    /// 選択中の全音符をクリップボードへコピーする（primary の ID を返す）。
    pub fn copy_selected(&mut self) -> Result<ScoreNoteId> {
        let primary = self
            .selected_note
            .ok_or_else(|| "no note selected".to_string())?;
        let ids = self.effective_selection();
        let mut notes: Vec<(ScoreNote, i64)> = Vec::new();
        for id in &ids {
            let note = self
                .editor
                .score()
                .note(*id)
                .cloned()
                .ok_or_else(|| "selected note no longer exists".to_string())?;
            let abs = self.absolute_tick(&note).unwrap_or(note.offset_ticks());
            notes.push((note, abs));
        }
        notes.sort_by_key(|(n, abs)| (*abs, n.id().as_u64()));
        self.clipboard_notes = notes;
        Ok(primary)
    }

    /// クリップボードに音符があるか。
    pub fn has_clipboard(&self) -> bool {
        !self.clipboard_notes.is_empty()
    }

    /// クリップボードの音符群を入力カーソル位置へ相対配置で貼り付ける（Undo 可能）。
    /// 新しい ID を採番し、タイ／ビーム／スラー／連符の記号は引き継がない。
    /// 貼付けた音符が全て選択状態になり、新しい ID 列を返す。
    /// 貼付け先が譜面の外にある場合は何も変更しない。
    pub fn paste_selection(&mut self) -> Result<Vec<ScoreNoteId>> {
        if self.clipboard_notes.is_empty() {
            return Err("clipboard is empty".into());
        }
        let anchor_abs = self
            .clipboard_notes
            .iter()
            .map(|(_, abs)| *abs)
            .min()
            .unwrap_or(0);
        let cursor = self.cursor_tick;
        let mut built: Vec<ScoreNote> = Vec::new();
        let mut new_ids: Vec<ScoreNoteId> = Vec::new();
        let mut max_end_rel: i64 = 0;
        for (src, src_abs) in &self.clipboard_notes {
            let target_abs = cursor + (src_abs - anchor_abs);
            let src_part = self
                .editor
                .score()
                .measure(src.measure_id())
                .map(|m| m.part_id())
                .or_else(|| self.active_part());
            let part_id = src_part.ok_or_else(|| "score has no part".to_string())?;
            let (measure_id, offset) = self
                .measure_and_offset_at_for(part_id, target_abs)
                .ok_or_else(|| "paste target is outside the score".to_string())?;
            let new_id = self.editor.score().alloc_note_id();
            let mut fields = NoteFields::from_note(src);
            fields.measure_id = measure_id;
            fields.offset_ticks = offset;
            fields.is_chord_tone = false;
            fields.tie_start = false;
            fields.tie_stop = false;
            fields.beams.clear();
            fields.slurs.clear();
            fields.tuplet_marks.clear();
            let note = fields.build(new_id).map_err(err)?;
            max_end_rel = max_end_rel.max(src_abs - anchor_abs + src.duration_ticks());
            new_ids.push(new_id);
            built.push(note);
        }
        let cmds: Vec<ScoreCommand> = built.into_iter().map(ScoreCommand::AddNote).collect();
        self.execute(ScoreCommand::Batch(cmds))?;
        self.set_selection(&new_ids);
        self.cursor_tick = cursor + max_end_rel;
        Ok(new_ids)
    }

    /// クリップボードの音符を入力カーソル位置へ貼り付ける（Undo 可能）。
    /// 先頭の貼付け音符 ID を返す（従来の単一音符 API と互換）。
    /// 新しい ID を採番し、タイ／ビーム／スラー／連符の記号は引き継がない
    /// （貼り付け先で意味が壊れるため）。カーソルは貼付けた音符の終端へ進む。
    pub fn paste_at_cursor(&mut self) -> Result<ScoreNoteId> {
        let ids = self.paste_selection()?;
        ids.into_iter()
            .next()
            .ok_or_else(|| "clipboard is empty".to_string())
    }

    /// [`Self::paste_at_cursor`] の短い別名。
    pub fn paste(&mut self) -> Result<ScoreNoteId> {
        self.paste_at_cursor()
    }

    // ---- 小節の追加／削除（新規譜面の小節数は new_score_with を参照） ----

    /// 指定小節数で新しい譜面へリセットする。
    pub fn reset_new_score_with_measures(&mut self, measures: usize) {
        *self = Self::new_score_with("Untitled Score", measures.max(1));
    }

    fn first_part_id(&self) -> Result<kss_score_model::PartId> {
        self.editor
            .score()
            .parts()
            .next()
            .map(|p| p.id())
            .ok_or_else(|| "score has no part".to_string())
    }

    fn measure_with_index(old: &Measure, new_index: u32) -> Measure {
        let number = if old.number().parse::<u32>().ok() == Some(old.index() + 1) {
            (new_index + 1).to_string()
        } else {
            old.number().to_string()
        };
        let mut m = Measure::new(
            old.id(),
            old.part_id(),
            new_index,
            number,
            old.width(),
            old.implicit(),
        );
        m.set_left_barline(old.left_barline().cloned());
        m.set_right_barline(old.right_barline().cloned());
        m
    }

    fn all_part_ids(&self) -> Vec<kss_score_model::PartId> {
        self.editor.score().parts().map(|p| p.id()).collect()
    }

    /// 末尾へ小節を 1 つ追加する（全パートへ同じ index／番号で追加、Undo 可能）。
    /// 最初のパートの新しい小節 ID を返す。
    pub fn add_measure(&mut self) -> Result<MeasureId> {
        let part_ids = self.all_part_ids();
        if part_ids.is_empty() {
            return Err("score has no part".to_string());
        }
        let index = self
            .editor
            .score()
            .measure_indices()
            .into_iter()
            .max()
            .map(|m| m + 1)
            .unwrap_or(0);
        let mut cmds = Vec::new();
        let mut first_id = None;
        for part_id in part_ids {
            let id = self.editor.score().alloc_measure_id();
            let measure = Measure::new(id, part_id, index, (index + 1).to_string(), None, None);
            cmds.push(ScoreCommand::AddMeasure(measure));
            if first_id.is_none() {
                first_id = Some(id);
            }
        }
        self.execute(ScoreCommand::Batch(cmds))?;
        first_id.ok_or_else(|| "score has no part".to_string())
    }

    /// [`Self::add_measure`] の別名。
    pub fn add_measure_at_end(&mut self) -> Result<MeasureId> {
        self.add_measure()
    }

    /// 選択中音符（無ければ入力カーソル）の小節の直後へ小節を挿入する。
    /// 後続小節の index／番号は全パートで繰り上げる（各操作は個別のコマンド）。
    pub fn insert_measure_after_current(&mut self) -> Result<MeasureId> {
        let part_ids = self.all_part_ids();
        if part_ids.is_empty() {
            return Err("score has no part".to_string());
        }
        let snapshot: Vec<Measure> = self.editor.score().measures().cloned().collect();
        if snapshot.is_empty() {
            return self.add_measure();
        }
        let target_index = self
            .selected_note_ref()
            .and_then(|n| self.editor.score().measure(n.measure_id()))
            .map(|m| m.index())
            .or_else(|| {
                self.measure_and_offset_at(self.cursor_tick)
                    .and_then(|(mid, _)| self.editor.score().measure(mid))
                    .map(|m| m.index())
            })
            .unwrap_or_else(|| snapshot.iter().map(|m| m.index()).max().unwrap_or(0));
        let mut cmds = Vec::new();
        for m in &snapshot {
            if m.index() > target_index {
                let shifted = Self::measure_with_index(m, m.index() + 1);
                cmds.push(ScoreCommand::UpdateMeasure(shifted));
            }
        }
        let mut first_id = None;
        for part_id in part_ids {
            let new_id = self.editor.score().alloc_measure_id();
            let measure = Measure::new(
                new_id,
                part_id,
                target_index + 1,
                (target_index + 2).to_string(),
                None,
                None,
            );
            cmds.push(ScoreCommand::AddMeasure(measure));
            if first_id.is_none() {
                first_id = Some(new_id);
            }
        }
        self.execute(ScoreCommand::Batch(cmds))?;
        first_id.ok_or_else(|| "score has no part".to_string())
    }

    /// 指定小節を削除する（同じ index の全パート小節と小節内要素を級聯削除、Undo 可能）。
    /// 最後の 1 小節は削除できない。後続小節は全パートで繰り下げる。
    pub fn remove_measure(&mut self, measure_id: MeasureId) -> Result<()> {
        let measure = self
            .editor
            .score()
            .measure(measure_id)
            .cloned()
            .ok_or_else(|| format!("measure {} not found", measure_id.as_u64()))?;
        if self.editor.score().measure_indices().len() <= 1 {
            return Err("cannot remove the only measure".into());
        }
        let removed_index = measure.index();
        let at_index: Vec<Measure> = self
            .editor
            .score()
            .measures()
            .filter(|m| m.index() == removed_index)
            .cloned()
            .collect();
        let selected_in_removed = self
            .selected_note_ref()
            .and_then(|n| self.editor.score().measure(n.measure_id()))
            .is_some_and(|m| m.index() == removed_index);
        let subsequent: Vec<Measure> = self
            .editor
            .score()
            .measures()
            .filter(|m| m.index() > removed_index)
            .cloned()
            .collect();
        let mut cmds = Vec::new();
        for m in &at_index {
            cmds.push(ScoreCommand::RemoveMeasure(m.id()));
        }
        for m in &subsequent {
            let shifted = Self::measure_with_index(m, m.index() - 1);
            cmds.push(ScoreCommand::UpdateMeasure(shifted));
        }
        self.execute(ScoreCommand::Batch(cmds))?;
        if selected_in_removed {
            {
                let first = self.first_note_id();
                self.set_primary_selection(first);
            }
        }
        Ok(())
    }

    /// 選択中音符（無ければ入力カーソル）の小節を削除する。削除した小節 ID を返す。
    pub fn remove_selected_measure(&mut self) -> Result<MeasureId> {
        let part_id = self
            .active_part()
            .or_else(|| self.first_part_id().ok())
            .ok_or_else(|| "score has no part".to_string())?;
        let score = self.editor.score();
        let target = self
            .selected_note_ref()
            .map(|n| n.measure_id())
            .or_else(|| {
                self.measure_and_offset_at(self.cursor_tick)
                    .map(|(id, _)| id)
            })
            .or_else(|| score.measures_of_part(part_id).last().map(|m| m.id()))
            .ok_or_else(|| "score has no measure".to_string())?;
        self.remove_measure(target)?;
        Ok(target)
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
        self.set_primary_selection(Some(id));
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
        if self
            .active_part
            .is_some_and(|id| self.editor.score().part(id).is_none())
        {
            self.active_part = self.editor.score().parts().next().map(|p| p.id());
            self.active_staff = 1;
        }
        self.prune_selection();
        if let Some(lyric) = &self.lyric
            && self.editor.score().note(lyric.note_id).is_none()
        {
            self.lyric = None;
        }
        self.last_error = None;
        self.playback_dirty = true;
        self.rebuild_layout();
    }

    // ---- 再生カーソル ----

    /// 再生位置（サンプル）を設定する（ホスト／音声コンテナのトランスポートから同期）。
    pub fn set_playback_sample(&mut self, sample: SamplePos) {
        self.playback_sample = SamplePos(sample.get().max(0));
        if self.playing {
            self.follow_playback_cursor();
        }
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
        self.follow_playback_cursor();
    }

    /// 再生を停止する（位置は保持）。
    pub fn stop(&mut self) {
        self.playing = false;
    }

    /// 再生中か。
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    /// 実時間出力の再生状態をカーソルへ同期する（内部時計は持たない）。
    pub fn sync_playing(&mut self, playing: bool) {
        self.playing = playing;
    }

    /// Playback の再構築が必要か（譜面編集・Undo・取込の後）。
    pub fn playback_dirty(&self) -> bool {
        self.playback_dirty
    }

    /// 実時間再生用に譜面から Playback を構築する。
    ///
    /// 再生イベント変換（タイ結合・リピート展開・強弱適用）は
    /// `kss-score-model`、エンジンへの写像は `kss-score-xml` の
    /// ブリッジに委譲する。
    pub fn build_playback(&mut self) -> Result<kss_engine::Playback> {
        let events = kss_score_xml::engine_bridge::engine_midi_events(self.editor.score());
        let sample_rate = self.editor.score().tempo_map().sample_rate().get();
        let engine = kss_engine::Engine::from_midi_events(sample_rate, 2, events).map_err(err)?;
        let playback = kss_engine::Playback::new(engine).map_err(err)?;
        self.playback_dirty = false;
        Ok(playback)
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
        self.follow_playback_cursor();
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

    /// MusicXML をファイルへ書き出す（既存ファイルは原子的置換で保護）。
    pub fn export_musicxml_file(&self, path: &Path) -> Result<()> {
        let xml = self.export_musicxml();
        kss_core::fileio::atomic_write(path, xml.as_bytes())
            .map_err(|e| format!("{} へ書き出せません: {e}", path.display()))
    }

    /// MusicXML 文字列を取り込み、モデル・レイアウト・履歴を作り直す。
    pub fn import_musicxml(&mut self, xml: &str) -> Result<ImportReport> {
        let sr = SampleRate::new(48_000).map_err(err)?;
        let bpm = MicroBpm::from_bpm_f64(120.0).map_err(err)?;
        let (score, report) = import_str(xml, sr, bpm).map_err(err)?;
        self.replace_score(score, report)
    }

    /// MusicXML ファイルを取り込む。失敗時は現在の譜面を変更しない。
    pub fn import_musicxml_file(&mut self, path: &Path) -> Result<ImportReport> {
        let result = self.import_musicxml_file_inner(path);
        if let Err(e) = &result {
            self.last_error = Some(e.clone());
        }
        result
    }

    fn import_musicxml_file_inner(&mut self, path: &Path) -> Result<ImportReport> {
        let xml = std::fs::read_to_string(path)
            .map_err(|e| format!("{} を読み取れません: {e}", path.display()))?;
        self.import_musicxml(&xml)
            .map_err(|e| format!("{} を取り込めません: {e}", path.display()))
    }

    /// プロジェクト読込で譜面を丸ごと差し替える（履歴は空に戻る）。
    pub fn replace_score_document(&mut self, score: Score) {
        self.editor = ScoreEditor::new(score);
        {
            let first = self.first_note_id();
            self.set_primary_selection(first);
        }
        self.active_part = self.editor.score().parts().next().map(|p| p.id());
        self.active_staff = 1;
        self.active_voice = 1;
        self.lyric = None;
        self.cursor_tick = 0;
        self.playback_sample = SamplePos::ZERO;
        self.playing = false;
        self.import_report = None;
        self.last_error = None;
        self.playback_dirty = true;
        self.rebuild_layout();
    }

    fn replace_score(&mut self, score: Score, report: ImportReport) -> Result<ImportReport> {
        let sr = SampleRate::new(48_000).map_err(err)?;
        let bpm = MicroBpm::from_bpm_f64(120.0).map_err(err)?;
        let _ = (sr, bpm);
        self.editor = ScoreEditor::new(score);
        {
            let first = self.first_note_id();
            self.set_primary_selection(first);
        }
        self.active_part = self.editor.score().parts().next().map(|p| p.id());
        self.active_staff = 1;
        self.active_voice = 1;
        self.lyric = None;
        self.cursor_tick = 0;
        self.playback_sample = SamplePos::ZERO;
        self.playing = false;
        self.import_report = Some(report.clone());
        self.last_error = None;
        self.playback_dirty = true;
        self.rebuild_layout();
        Ok(report)
    }

    // ---- ヘルパー ----

    fn measure_and_offset_at(&self, tick: i64) -> Option<(kss_score_model::MeasureId, i64)> {
        let part_id = self.active_part()?;
        self.measure_and_offset_at_for(part_id, tick)
    }

    fn measure_and_offset_at_for(
        &self,
        part_id: PartId,
        tick: i64,
    ) -> Option<(kss_score_model::MeasureId, i64)> {
        let score = self.editor.score();
        let measures = score.measures_of_part(part_id);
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

const STEPS: [Step; 7] = [
    Step::C,
    Step::D,
    Step::E,
    Step::F,
    Step::G,
    Step::A,
    Step::B,
];

/// 音名を段階単位でずらす（B→C でオクターブが上がる）。
fn shift_step(step: Step, octave: i32, delta: i32) -> (Step, i32) {
    let idx = STEPS.iter().position(|s| *s == step).unwrap_or(0) as i32;
    let total = idx + delta;
    let new_idx = total.rem_euclid(7);
    let oct_delta = total.div_euclid(7);
    (STEPS[new_idx as usize], octave + oct_delta)
}

/// MIDI 音高をシャープ綴り（C, C#, D, ...）へ変換する。
fn spell_sharp(midi: i32) -> (Step, i32, Option<Accidental>) {
    const SPELL: [(Step, Option<Accidental>); 12] = [
        (Step::C, None),
        (Step::C, Some(Accidental::Sharp)),
        (Step::D, None),
        (Step::D, Some(Accidental::Sharp)),
        (Step::E, None),
        (Step::F, None),
        (Step::F, Some(Accidental::Sharp)),
        (Step::G, None),
        (Step::G, Some(Accidental::Sharp)),
        (Step::A, None),
        (Step::A, Some(Accidental::Sharp)),
        (Step::B, None),
    ];
    let pc = midi.rem_euclid(12) as usize;
    let octave = midi.div_euclid(12) - 1;
    let (step, acc) = SPELL[pc];
    (step, octave, acc)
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

#[derive(Debug, Clone, PartialEq)]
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
