//! コマンドベース Undo/Redo（kss-core と同方式: 検証済みプリミティブ列を履歴へ積む）。
//!
//! 削除の級聯: パート削除はその小節・小節内要素ごと、小節削除は小節内要素ごと
//! 削除する。いずれも Undo で元のエンティティ（版を含む）が復元される。
//! メトロノーム指示の追加・更新・削除時はテンポマップを再構築する。

use crate::error::{Result, ScoreError};
use crate::model::{
    Direction, DirectionId, Measure, MeasureId, Part, PartId, Score, ScoreNote, ScoreNoteId,
    StaffAttributes, StaffAttributesId, validate_score_note_params,
};
use kss_core::TempoMap;

/// 編集コマンド。データのみを持ち、実行は [`ScoreHistory::execute`] が検証付きで行う。
#[derive(Debug, Clone)]
pub enum ScoreCommand {
    /// タイトルを変更する。
    SetTitle(String),
    AddPart(Part),
    RemovePart(PartId),
    /// パートを置き換える（同一 ID）。
    UpdatePart(Part),
    /// パートの表示順を置き換える（全パートの置換順序でなければならない）。
    ReorderParts(Vec<PartId>),
    AddMeasure(Measure),
    RemoveMeasure(MeasureId),
    /// 小節を置き換える（同一 ID。タイトル相当の小節線変更等）。
    UpdateMeasure(Measure),
    AddNote(ScoreNote),
    RemoveNote(ScoreNoteId),
    /// 音符／休符を置き換える（同一 ID）。
    UpdateNote(ScoreNote),
    AddDirection(Direction),
    RemoveDirection(DirectionId),
    /// 指示を置き換える（同一 ID）。
    UpdateDirection(Direction),
    AddAttributes(StaffAttributes),
    RemoveAttributes(StaffAttributesId),
    /// スタッフ属性を置き換える（同一 ID）。
    UpdateAttributes(StaffAttributes),
    /// 複数コマンドを 1 回の Undo/Redo 単位としてまとめて適用する。
    Batch(Vec<ScoreCommand>),
}

impl ScoreCommand {
    pub fn label(&self) -> String {
        match self {
            ScoreCommand::SetTitle(_) => "set score title".into(),
            ScoreCommand::AddPart(p) => format!("add part {}", p.id().as_u64()),
            ScoreCommand::RemovePart(id) => format!("remove part {}", id.as_u64()),
            ScoreCommand::UpdatePart(p) => format!("update part {}", p.id().as_u64()),
            ScoreCommand::ReorderParts(_) => "reorder parts".into(),
            ScoreCommand::AddMeasure(m) => format!("add measure {}", m.id().as_u64()),
            ScoreCommand::RemoveMeasure(id) => format!("remove measure {}", id.as_u64()),
            ScoreCommand::UpdateMeasure(m) => format!("update measure {}", m.id().as_u64()),
            ScoreCommand::AddNote(n) => format!("add score note {}", n.id().as_u64()),
            ScoreCommand::RemoveNote(id) => format!("remove score note {}", id.as_u64()),
            ScoreCommand::UpdateNote(n) => format!("update score note {}", n.id().as_u64()),
            ScoreCommand::AddDirection(d) => format!("add direction {}", d.id().as_u64()),
            ScoreCommand::RemoveDirection(id) => format!("remove direction {}", id.as_u64()),
            ScoreCommand::UpdateDirection(d) => format!("update direction {}", d.id().as_u64()),
            ScoreCommand::AddAttributes(a) => {
                format!("add staff attributes {}", a.id().as_u64())
            }
            ScoreCommand::RemoveAttributes(id) => {
                format!("remove staff attributes {}", id.as_u64())
            }
            ScoreCommand::UpdateAttributes(a) => {
                format!("update staff attributes {}", a.id().as_u64())
            }
            ScoreCommand::Batch(cmds) => {
                if cmds.is_empty() {
                    "batch edit".into()
                } else {
                    format!("{} ({} edits)", cmds[0].label(), cmds.len())
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
enum Primitive {
    SetTitle(String),
    UpsertPart(Part),
    DeletePart(PartId),
    UpsertMeasure(Measure),
    DeleteMeasure(MeasureId),
    UpsertNote(ScoreNote),
    DeleteNote(ScoreNoteId),
    UpsertDirection(Direction),
    DeleteDirection(DirectionId),
    UpsertAttributes(StaffAttributes),
    DeleteAttributes(StaffAttributesId),
    SetTempoMap(TempoMap),
    SetPartOrder(Vec<PartId>),
}

fn apply_primitive(score: &mut Score, p: &Primitive) {
    match p {
        Primitive::SetTitle(t) => score.set_title_raw(t.clone()),
        Primitive::UpsertPart(v) => score.insert_part(v.clone()),
        Primitive::DeletePart(id) => score.remove_part_raw(*id),
        Primitive::UpsertMeasure(v) => score.insert_measure(v.clone()),
        Primitive::DeleteMeasure(id) => score.remove_measure_raw(*id),
        Primitive::UpsertNote(v) => score.insert_note(v.clone()),
        Primitive::DeleteNote(id) => score.remove_note_raw(*id),
        Primitive::UpsertDirection(v) => score.insert_direction(v.clone()),
        Primitive::DeleteDirection(id) => score.remove_direction_raw(*id),
        Primitive::UpsertAttributes(v) => score.insert_attributes(v.clone()),
        Primitive::DeleteAttributes(id) => score.remove_attributes_raw(*id),
        Primitive::SetTempoMap(m) => score.set_tempo_map_raw(m.clone()),
        Primitive::SetPartOrder(o) => score.set_part_order_raw(o.clone()),
    }
}

fn bumped(version: u64) -> u64 {
    version.saturating_add(1)
}

/// プリミティブ列を適用した後のテンポマップを、複製上で再構築して求める。
/// 履歴には結果のスナップショット（SetTempoMap）を積むため Undo でも正確に戻る。
fn tempo_map_after(score: &Score, prims: &[Primitive]) -> TempoMap {
    let mut clone = score.clone();
    for p in prims {
        apply_primitive(&mut clone, p);
    }
    clone.rebuild_tempo_map();
    clone.tempo_map().clone()
}

fn plan(score: &Score, cmd: &ScoreCommand) -> Result<(Vec<Primitive>, Vec<Primitive>)> {
    match cmd {
        ScoreCommand::SetTitle(t) => Ok((
            vec![Primitive::SetTitle(t.clone())],
            vec![Primitive::SetTitle(score.title().to_string())],
        )),
        ScoreCommand::AddPart(part) => {
            if score.part(part.id()).is_some() {
                return Err(ScoreError::DuplicateId(format!(
                    "part {} already exists",
                    part.id().as_u64()
                )));
            }
            let mut p = part.clone();
            p.set_version(1);
            Ok((
                vec![Primitive::UpsertPart(p)],
                vec![Primitive::DeletePart(part.id())],
            ))
        }
        ScoreCommand::UpdatePart(part) => {
            let old = score
                .part(part.id())
                .ok_or(ScoreError::PartNotFound(part.id()))?
                .clone();
            if part.staff_count() == 0 {
                return Err(ScoreError::InvalidInput(
                    "staff_count must be positive".into(),
                ));
            }
            let mut new = part.clone();
            new.set_version(bumped(old.version()));
            Ok((
                vec![Primitive::UpsertPart(new)],
                vec![Primitive::UpsertPart(old)],
            ))
        }
        ScoreCommand::ReorderParts(order) => {
            let current: Vec<PartId> = score.part_order().to_vec();
            let mut sorted_new = order.clone();
            sorted_new.sort_by_key(|id| id.as_u64());
            let mut sorted_cur = current.clone();
            sorted_cur.sort_by_key(|id| id.as_u64());
            if sorted_new != sorted_cur {
                return Err(ScoreError::InvalidInput(
                    "reorder parts must be a permutation of all parts".into(),
                ));
            }
            Ok((
                vec![Primitive::SetPartOrder(order.clone())],
                vec![Primitive::SetPartOrder(current)],
            ))
        }
        ScoreCommand::RemovePart(id) => {
            let part = score
                .part(*id)
                .ok_or(ScoreError::PartNotFound(*id))?
                .clone();
            let measures: Vec<Measure> = score
                .measures_map()
                .values()
                .filter(|m| m.part_id() == *id)
                .cloned()
                .collect();
            let measure_ids: Vec<MeasureId> = measures.iter().map(|m| m.id()).collect();
            let notes: Vec<ScoreNote> = score
                .notes_map()
                .values()
                .filter(|n| measure_ids.contains(&n.measure_id()))
                .cloned()
                .collect();
            let directions: Vec<Direction> = score
                .directions_map()
                .values()
                .filter(|d| measure_ids.contains(&d.measure_id()))
                .cloned()
                .collect();
            let attributes: Vec<StaffAttributes> = score
                .attributes_map()
                .values()
                .filter(|a| measure_ids.contains(&a.measure_id()))
                .cloned()
                .collect();
            let mut forward = Vec::new();
            for n in &notes {
                forward.push(Primitive::DeleteNote(n.id()));
            }
            for d in &directions {
                forward.push(Primitive::DeleteDirection(d.id()));
            }
            for a in &attributes {
                forward.push(Primitive::DeleteAttributes(a.id()));
            }
            for m in &measures {
                forward.push(Primitive::DeleteMeasure(m.id()));
            }
            forward.push(Primitive::DeletePart(*id));
            // テンポは末尾の SetTempoMap で確定する。
            let mut inverse = vec![Primitive::UpsertPart(part)];
            inverse.extend(measures.iter().cloned().map(Primitive::UpsertMeasure));
            inverse.extend(notes.iter().cloned().map(Primitive::UpsertNote));
            inverse.extend(directions.iter().cloned().map(Primitive::UpsertDirection));
            inverse.extend(attributes.iter().cloned().map(Primitive::UpsertAttributes));
            forward.push(Primitive::SetTempoMap(tempo_map_after(score, &forward)));
            inverse.push(Primitive::SetTempoMap(tempo_map_after(score, &inverse)));
            inverse.push(Primitive::SetPartOrder(score.part_order().to_vec()));
            Ok((forward, inverse))
        }
        ScoreCommand::AddMeasure(measure) => {
            if score.measure(measure.id()).is_some() {
                return Err(ScoreError::DuplicateId(format!(
                    "measure {} already exists",
                    measure.id().as_u64()
                )));
            }
            if score.part(measure.part_id()).is_none() {
                return Err(ScoreError::PartNotFound(measure.part_id()));
            }
            let mut m = measure.clone();
            m.set_version(1);
            Ok((
                vec![Primitive::UpsertMeasure(m)],
                vec![Primitive::DeleteMeasure(measure.id())],
            ))
        }
        ScoreCommand::UpdateMeasure(measure) => {
            let old = score
                .measure(measure.id())
                .ok_or(ScoreError::MeasureNotFound(measure.id()))?
                .clone();
            if score.part(measure.part_id()).is_none() {
                return Err(ScoreError::PartNotFound(measure.part_id()));
            }
            let mut new = measure.clone();
            new.set_version(bumped(old.version()));
            Ok((
                vec![Primitive::UpsertMeasure(new)],
                vec![Primitive::UpsertMeasure(old)],
            ))
        }
        ScoreCommand::RemoveMeasure(id) => {
            let old = score
                .measure(*id)
                .ok_or(ScoreError::MeasureNotFound(*id))?
                .clone();
            let notes: Vec<ScoreNote> = score
                .notes_map()
                .values()
                .filter(|n| n.measure_id() == *id)
                .cloned()
                .collect();
            let directions: Vec<Direction> = score
                .directions_map()
                .values()
                .filter(|d| d.measure_id() == *id)
                .cloned()
                .collect();
            let attributes: Vec<StaffAttributes> = score
                .attributes_map()
                .values()
                .filter(|a| a.measure_id() == *id)
                .cloned()
                .collect();
            let mut forward = Vec::new();
            for n in &notes {
                forward.push(Primitive::DeleteNote(n.id()));
            }
            for d in &directions {
                forward.push(Primitive::DeleteDirection(d.id()));
            }
            for a in &attributes {
                forward.push(Primitive::DeleteAttributes(a.id()));
            }
            forward.push(Primitive::DeleteMeasure(*id));
            // テンポは末尾の SetTempoMap で確定する。
            let mut inverse = vec![Primitive::UpsertMeasure(old)];
            inverse.extend(notes.iter().cloned().map(Primitive::UpsertNote));
            inverse.extend(directions.iter().cloned().map(Primitive::UpsertDirection));
            inverse.extend(attributes.iter().cloned().map(Primitive::UpsertAttributes));
            forward.push(Primitive::SetTempoMap(tempo_map_after(score, &forward)));
            inverse.push(Primitive::SetTempoMap(tempo_map_after(score, &inverse)));
            Ok((forward, inverse))
        }
        ScoreCommand::AddNote(note) => {
            if score.note(note.id()).is_some() {
                return Err(ScoreError::DuplicateId(format!(
                    "score note {} already exists",
                    note.id().as_u64()
                )));
            }
            if score.measure(note.measure_id()).is_none() {
                return Err(ScoreError::MeasureNotFound(note.measure_id()));
            }
            validate_score_note_params(note.duration_ticks(), note.offset_ticks(), note.kind())?;
            let mut n = note.clone();
            n.set_version(1);
            Ok((
                vec![Primitive::UpsertNote(n)],
                vec![Primitive::DeleteNote(note.id())],
            ))
        }
        ScoreCommand::UpdateNote(note) => {
            let old = score
                .note(note.id())
                .ok_or(ScoreError::NoteNotFound(note.id()))?
                .clone();
            if score.measure(note.measure_id()).is_none() {
                return Err(ScoreError::MeasureNotFound(note.measure_id()));
            }
            validate_score_note_params(note.duration_ticks(), note.offset_ticks(), note.kind())?;
            let mut new = note.clone();
            new.set_version(bumped(old.version()));
            Ok((
                vec![Primitive::UpsertNote(new)],
                vec![Primitive::UpsertNote(old)],
            ))
        }
        ScoreCommand::RemoveNote(id) => {
            let old = score
                .note(*id)
                .ok_or(ScoreError::NoteNotFound(*id))?
                .clone();
            Ok((
                vec![Primitive::DeleteNote(*id)],
                vec![Primitive::UpsertNote(old)],
            ))
        }
        ScoreCommand::AddDirection(direction) => {
            if score.direction(direction.id()).is_some() {
                return Err(ScoreError::DuplicateId(format!(
                    "direction {} already exists",
                    direction.id().as_u64()
                )));
            }
            if score.measure(direction.measure_id()).is_none() {
                return Err(ScoreError::MeasureNotFound(direction.measure_id()));
            }
            let mut d = direction.clone();
            d.set_version(1);
            let is_tempo = d.kind().tempo_micro_bpm().is_some();
            let mut forward = vec![Primitive::UpsertDirection(d)];
            let mut inverse = vec![Primitive::DeleteDirection(direction.id())];
            if is_tempo {
                forward.push(Primitive::SetTempoMap(tempo_map_after(score, &forward)));
                inverse.push(Primitive::SetTempoMap(tempo_map_after(score, &inverse)));
            }
            Ok((forward, inverse))
        }
        ScoreCommand::UpdateDirection(direction) => {
            let old = score
                .direction(direction.id())
                .ok_or(ScoreError::DirectionNotFound(direction.id()))?
                .clone();
            if score.measure(direction.measure_id()).is_none() {
                return Err(ScoreError::MeasureNotFound(direction.measure_id()));
            }
            let mut new = direction.clone();
            new.set_version(bumped(old.version()));
            let is_tempo =
                new.kind().tempo_micro_bpm().is_some() || old.kind().tempo_micro_bpm().is_some();
            let mut forward = vec![Primitive::UpsertDirection(new)];
            let mut inverse = vec![Primitive::UpsertDirection(old)];
            if is_tempo {
                forward.push(Primitive::SetTempoMap(tempo_map_after(score, &forward)));
                inverse.push(Primitive::SetTempoMap(tempo_map_after(score, &inverse)));
            }
            Ok((forward, inverse))
        }
        ScoreCommand::RemoveDirection(id) => {
            let old = score
                .direction(*id)
                .ok_or(ScoreError::DirectionNotFound(*id))?
                .clone();
            let is_tempo = old.kind().tempo_micro_bpm().is_some();
            let mut forward = vec![Primitive::DeleteDirection(*id)];
            let mut inverse = vec![Primitive::UpsertDirection(old)];
            if is_tempo {
                forward.push(Primitive::SetTempoMap(tempo_map_after(score, &forward)));
                inverse.push(Primitive::SetTempoMap(tempo_map_after(score, &inverse)));
            }
            Ok((forward, inverse))
        }
        ScoreCommand::AddAttributes(attrs) => {
            if score.attributes(attrs.id()).is_some() {
                return Err(ScoreError::DuplicateId(format!(
                    "staff attributes {} already exists",
                    attrs.id().as_u64()
                )));
            }
            if score.measure(attrs.measure_id()).is_none() {
                return Err(ScoreError::MeasureNotFound(attrs.measure_id()));
            }
            let mut a = attrs.clone();
            a.set_version(1);
            Ok((
                vec![Primitive::UpsertAttributes(a)],
                vec![Primitive::DeleteAttributes(attrs.id())],
            ))
        }
        ScoreCommand::UpdateAttributes(attrs) => {
            let old = score
                .attributes(attrs.id())
                .ok_or(ScoreError::AttributesNotFound(attrs.id()))?
                .clone();
            if score.measure(attrs.measure_id()).is_none() {
                return Err(ScoreError::MeasureNotFound(attrs.measure_id()));
            }
            let mut new = attrs.clone();
            new.set_version(bumped(old.version()));
            Ok((
                vec![Primitive::UpsertAttributes(new)],
                vec![Primitive::UpsertAttributes(old)],
            ))
        }
        ScoreCommand::RemoveAttributes(id) => {
            let old = score
                .attributes(*id)
                .ok_or(ScoreError::AttributesNotFound(*id))?
                .clone();
            Ok((
                vec![Primitive::DeleteAttributes(*id)],
                vec![Primitive::UpsertAttributes(old)],
            ))
        }
        ScoreCommand::Batch(cmds) => {
            let mut work = score.clone();
            let mut forward: Vec<Primitive> = Vec::new();
            let mut inverse_groups: Vec<Vec<Primitive>> = Vec::new();
            for cmd in cmds {
                let (f, inv) = plan(&work, cmd)?;
                for p in &f {
                    apply_primitive(&mut work, p);
                }
                forward.extend(f);
                inverse_groups.push(inv);
            }
            let mut inverse: Vec<Primitive> = Vec::new();
            for group in inverse_groups.into_iter().rev() {
                inverse.extend(group);
            }
            Ok((forward, inverse))
        }
    }
}

#[derive(Debug)]
struct HistoryEntry {
    label: String,
    forward: Vec<Primitive>,
    inverse: Vec<Primitive>,
}

/// Undo/Redo 履歴。capacity 0 = 無制限。
#[derive(Debug)]
pub struct ScoreHistory {
    undo_stack: Vec<HistoryEntry>,
    redo_stack: Vec<HistoryEntry>,
    capacity: usize,
}

impl Default for ScoreHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl ScoreHistory {
    pub fn new() -> Self {
        ScoreHistory {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            capacity: 0,
        }
    }
    pub fn with_capacity(capacity: usize) -> Self {
        ScoreHistory {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            capacity,
        }
    }
    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }
    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }
    pub fn peek_undo_label(&self) -> Option<&str> {
        self.undo_stack.last().map(|e| e.label.as_str())
    }

    /// コマンドを検証・適用し履歴に積む。検証失敗時は一切変更されない。
    pub fn execute(&mut self, score: &mut Score, cmd: ScoreCommand) -> Result<()> {
        let label = cmd.label();
        let (forward, inverse) = plan(score, &cmd)?;
        for p in &forward {
            apply_primitive(score, p);
        }
        score.bump_revision();
        self.undo_stack.push(HistoryEntry {
            label,
            forward,
            inverse,
        });
        self.redo_stack.clear();
        if self.capacity > 0 {
            while self.undo_stack.len() > self.capacity {
                self.undo_stack.remove(0);
            }
        }
        Ok(())
    }

    pub fn undo(&mut self, score: &mut Score) -> Result<String> {
        let entry = self.undo_stack.pop().ok_or(ScoreError::NothingToUndo)?;
        for p in &entry.inverse {
            apply_primitive(score, p);
        }
        score.bump_revision();
        let label = entry.label.clone();
        self.redo_stack.push(entry);
        Ok(label)
    }

    pub fn redo(&mut self, score: &mut Score) -> Result<String> {
        let entry = self.redo_stack.pop().ok_or(ScoreError::NothingToRedo)?;
        for p in &entry.forward {
            apply_primitive(score, p);
        }
        score.bump_revision();
        let label = entry.label.clone();
        self.undo_stack.push(entry);
        Ok(label)
    }

    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }
}

/// ドキュメント＋履歴の簡易エディタ。
#[derive(Debug)]
pub struct ScoreEditor {
    score: Score,
    history: ScoreHistory,
}

impl ScoreEditor {
    pub fn new(score: Score) -> Self {
        ScoreEditor {
            score,
            history: ScoreHistory::new(),
        }
    }
    pub fn with_capacity(score: Score, capacity: usize) -> Self {
        ScoreEditor {
            score,
            history: ScoreHistory::with_capacity(capacity),
        }
    }
    pub fn score(&self) -> &Score {
        &self.score
    }
    pub fn score_mut(&mut self) -> &mut Score {
        &mut self.score
    }
    pub fn history(&self) -> &ScoreHistory {
        &self.history
    }
    pub fn execute(&mut self, cmd: ScoreCommand) -> Result<()> {
        self.history.execute(&mut self.score, cmd)
    }
    pub fn undo(&mut self) -> Result<String> {
        self.history.undo(&mut self.score)
    }
    pub fn redo(&mut self) -> Result<String> {
        self.history.redo(&mut self.score)
    }
}
