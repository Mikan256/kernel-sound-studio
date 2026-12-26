//! スコア → 再生イベント変換。
//!
//! - テンポマップ（kss-core [`TempoMap`]）でティックをサンプルへ変換する。
//! - タイで結ばれた同音高の連続音符は 1 音として鳴らす。
//! - リピート（前方→後方）は小節単位で展開する。終了記号（volta）は未対応で無視する。
//! - 強弱指示がベロシティを決め、アクセント系は持ち上げ、スタッカート系は発音長を短くする。
//!   スラーは再生長に影響させない。

use std::collections::{BTreeMap, HashMap};

use kss_core::{SamplePos, TickPos};

use crate::model::{
    Articulation, DirectionKind, Measure, MeasureId, PartId, RepeatDirection, Score, ScoreNoteId,
};

/// 再生用に解決済みの 1 音（タイ結合後）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaybackNote {
    pub part_id: PartId,
    pub measure_id: MeasureId,
    /// 先頭音符の ID。
    pub note_id: ScoreNoteId,
    pub pitch: u8,
    pub velocity: u8,
    /// 展開後の開始ティック。
    pub start_tick: i64,
    /// 展開後の終端ティック（タイ結合後、アーティキュレーション適用前）。
    pub end_tick: i64,
    pub start_sample: SamplePos,
    /// 実際の発音終端サンプル（スタッカート等を適用後）。
    pub end_sample: SamplePos,
}

/// 再生イベント（サンプル位置つき NoteOn/Off）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct PlaybackEvent {
    pub sample: SamplePos,
    pub kind: PlaybackEventKind,
    pub part_id: PartId,
    pub note_id: ScoreNoteId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PlaybackEventKind {
    NoteOff { pitch: u8 },
    NoteOn { pitch: u8, velocity: u8 },
}

impl PlaybackEventKind {
    pub fn pitch(&self) -> u8 {
        match *self {
            PlaybackEventKind::NoteOff { pitch } => pitch,
            PlaybackEventKind::NoteOn { pitch, .. } => pitch,
        }
    }
}

/// 強弱の適用を長さに反映する係数（分子/分母）。
fn sounding_fraction(articulations: &[Articulation]) -> (i64, i64) {
    let mut num: i64 = 1;
    let mut den: i64 = 1;
    for a in articulations {
        match a {
            Articulation::Staccato | Articulation::DetachedLegato => {
                num = 1;
                den = 2;
            }
            Articulation::Staccatissimo => {
                num = 1;
                den = 4;
            }
            Articulation::Spiccato => {
                num = 3;
                den = 4;
            }
            _ => {}
        }
    }
    (num, den)
}

fn velocity_for(
    score: &Score,
    starts: &BTreeMap<u32, i64>,
    part_id: PartId,
    abs_tick: i64,
    articulations: &[Articulation],
) -> u8 {
    // パート内の該当位置以前の最後の強弱指示（無ければ既定 80）。
    let mut best: Option<(i64, u64, u8)> = None;
    for d in score.directions() {
        let base = match d.kind() {
            DirectionKind::Dynamics(_) => d,
            _ => continue,
        };
        let Some(m) = score.measure(base.measure_id()) else {
            continue;
        };
        if m.part_id() != part_id {
            continue;
        }
        let Some(start) = starts.get(&m.index()) else {
            continue;
        };
        let tick = start.saturating_add(base.offset_ticks());
        if tick > abs_tick {
            continue;
        }
        if let DirectionKind::Dynamics(dyn_) = base.kind() {
            let v = dyn_.velocity();
            if v == 0 {
                continue;
            }
            let cand = (tick, base.id().as_u64(), v);
            if best.is_none_or(|b| (cand.0, cand.1) >= (b.0, b.1)) {
                best = Some(cand);
            }
        }
    }
    let mut vel: i32 = best.map(|b| b.2 as i32).unwrap_or(80);
    // sf 系は直後の音だけを強調する近似として扱い、それ以外は持続させる。
    for a in articulations {
        match a {
            Articulation::Accent
            | Articulation::StrongAccent
            | Articulation::Marcato
            | Articulation::Stress => vel += 16,
            Articulation::SoftAccent => vel -= 8,
            _ => {}
        }
    }
    vel.clamp(1, 127) as u8
}

/// リピート展開した小節 index 列を作る。
fn expanded_measure_sequence(score: &Score) -> Vec<u32> {
    let indices = score.measure_indices();
    if indices.is_empty() {
        return Vec::new();
    }
    let measure_at = |idx: u32| -> Option<&Measure> {
        // 代表小節: 最も小さい ID のパートの小節（リピート情報は通常一致する）。
        score
            .measures()
            .filter(|m| m.index() == idx)
            .min_by_key(|m| m.part_id().as_u64())
    };
    let has_forward_repeat = |m: &Measure| -> bool {
        m.left_barline()
            .and_then(|b| b.repeat)
            .is_some_and(|r| r.direction == RepeatDirection::Forward)
    };
    let backward_repeat = |m: &Measure| -> Option<Option<u32>> {
        let r = m.right_barline()?.repeat?;
        if r.direction == RepeatDirection::Backward {
            Some(r.times)
        } else {
            None
        }
    };

    let mut seq: Vec<u32> = Vec::new();
    let mut pos_in_indices = 0usize;
    let mut repeat_start_pos = 0usize;
    // 後方リピート対象位置ごとの再生回数。
    let mut backward_played: HashMap<usize, u32> = HashMap::new();
    let max_steps = 100_000usize;
    let mut steps = 0usize;
    while pos_in_indices < indices.len() {
        steps += 1;
        if steps > max_steps {
            break;
        }
        let idx = indices[pos_in_indices];
        seq.push(idx);
        let Some(m) = measure_at(idx) else {
            pos_in_indices += 1;
            continue;
        };
        if has_forward_repeat(m) {
            repeat_start_pos = pos_in_indices;
        }
        if let Some(times) = backward_repeat(m) {
            let total = times.unwrap_or(2).max(1);
            let played = backward_played.entry(pos_in_indices).or_insert(0);
            *played += 1;
            if *played < total {
                pos_in_indices = repeat_start_pos;
                continue;
            }
            // この後方リピートは完了。内側の開始位置を巻き戻す。
        }
        pos_in_indices += 1;
    }
    seq
}

/// スコアを再生ノート列へ変換する（タイ結合・リピート展開・強弱／アーティキュレーション適用済み）。
pub fn playback_notes(score: &Score) -> Vec<PlaybackNote> {
    let starts: BTreeMap<u32, i64> = score.measure_start_ticks().into_iter().collect();
    let sequence = expanded_measure_sequence(score);

    // 小節 index → パート → 小節 ID
    let measure_id_of = |part_id: PartId, index: u32| -> Option<MeasureId> {
        score
            .measures()
            .filter(|m| m.part_id() == part_id && m.index() == index)
            .map(|m| m.id())
            .min()
    };
    let part_ids: Vec<PartId> = score.parts().map(|p| p.id()).collect();

    // 展開後の累積（ティック／サンプル）。
    let tempo = score.tempo_map();
    let mut expanded_tick: i64 = 0;
    let mut expanded_sample: i64 = 0;

    // タイ結合の作業列: (part, staff, voice, pitch) ごとに現在開いている音。
    #[derive(Debug)]
    struct RawNote {
        part_id: PartId,
        measure_id: MeasureId,
        note_id: ScoreNoteId,
        staff: u32,
        voice: u32,
        pitch: u8,
        velocity: u8,
        start_tick: i64,
        tick_end: i64,
        start_sample: i64,
        score_end_sample: i64, // 分数適用前の終端（サンプル、展開系）
        fraction: (i64, i64),
        tie_start: bool,
        tie_stop: bool,
    }
    let mut raw: Vec<RawNote> = Vec::new();

    for &index in &sequence {
        let dur_ticks = score.measure_duration_ticks(index);
        let score_start_tick = *starts.get(&index).unwrap_or(&0);
        let score_start_sample = tempo.ticks_to_samples(TickPos(score_start_tick)).get();
        let score_end_sample = tempo
            .ticks_to_samples(TickPos(score_start_tick.saturating_add(dur_ticks)))
            .get();
        let measure_sample_len = (score_end_sample - score_start_sample).max(0);

        for &part_id in &part_ids {
            let Some(mid) = measure_id_of(part_id, index) else {
                continue;
            };
            let notes = score.notes_in_measure(mid);
            // この小節の強弱は「スコア上の絶対ティック」で解決する。
            for n in &notes {
                let Some(pitch) = n.midi_pitch() else {
                    continue;
                };
                let abs_score_tick = score_start_tick.saturating_add(n.offset_ticks());
                let vel = velocity_for(score, &starts, part_id, abs_score_tick, n.articulations());
                let rel_start =
                    tempo.ticks_to_samples(TickPos(abs_score_tick)).get() - score_start_sample;
                let rel_end = tempo
                    .ticks_to_samples(TickPos(abs_score_tick.saturating_add(n.duration_ticks())))
                    .get()
                    - score_start_sample;
                raw.push(RawNote {
                    part_id,
                    measure_id: mid,
                    note_id: n.id(),
                    staff: n.staff(),
                    voice: n.voice(),
                    pitch,
                    velocity: vel,
                    start_tick: expanded_tick.saturating_add(n.offset_ticks()),
                    tick_end: expanded_tick
                        .saturating_add(n.offset_ticks().saturating_add(n.duration_ticks())),
                    start_sample: expanded_sample.saturating_add(rel_start),
                    score_end_sample: expanded_sample.saturating_add(rel_end),
                    fraction: sounding_fraction(n.articulations()),
                    tie_start: n.tie_start(),
                    tie_stop: n.tie_stop(),
                });
            }
        }

        expanded_tick = expanded_tick.saturating_add(dur_ticks);
        expanded_sample = expanded_sample.saturating_add(measure_sample_len);
    }

    // タイ結合: (part, staff, voice, pitch) ごとに順に処理する。
    // raw は展開順（小節順→offset順）であり、同一キー内では時間順になる。
    #[derive(Debug, Clone)]
    struct Open {
        idx: usize, // out への index
        end_tick: i64,
        end_sample: i64,
        tie_start: bool,
    }
    let mut out: Vec<PlaybackNote> = Vec::new();
    let mut open: HashMap<(PartId, u32, u32, u8), Open> = HashMap::new();
    for r in raw {
        let key = (r.part_id, r.staff, r.voice, r.pitch);
        let can_merge = r.tie_stop
            && open
                .get(&key)
                .is_some_and(|o| o.tie_start && o.end_tick == r.start_tick);
        // スタッカート等はタイ結合後の先頭音の分数だけを適用する。
        let end_sample = {
            let start = r.start_sample;
            let len = (r.score_end_sample - start).max(0);
            start + len * r.fraction.0 / r.fraction.1.max(1)
        };
        if can_merge {
            let o = open.get(&key).unwrap();
            let out_idx = o.idx;
            let note = &mut out[out_idx];
            note.end_tick = r.tick_end;
            note.end_sample = SamplePos(end_sample.max(note.start_sample.get()));
            let entry = open.get_mut(&key).unwrap();
            entry.end_tick = r.tick_end;
            entry.end_sample = end_sample;
            entry.tie_start = r.tie_start;
        } else {
            let idx = out.len();
            out.push(PlaybackNote {
                part_id: r.part_id,
                measure_id: r.measure_id,
                note_id: r.note_id,
                pitch: r.pitch,
                velocity: r.velocity,
                start_tick: r.start_tick,
                end_tick: r.tick_end,
                start_sample: SamplePos(r.start_sample),
                end_sample: SamplePos(end_sample.max(r.start_sample)),
            });
            open.insert(
                key,
                Open {
                    idx,
                    end_tick: r.tick_end,
                    end_sample,
                    tie_start: r.tie_start,
                },
            );
        }
    }

    out.sort_by_key(|n| {
        (
            n.start_sample.get(),
            n.part_id.as_u64(),
            n.pitch,
            n.note_id.as_u64(),
        )
    });
    out
}

/// スコアを再生イベント列へ変換する（NoteOff を同サンプルで先行させる順序）。
pub fn playback_events(score: &Score) -> Vec<PlaybackEvent> {
    let mut events = Vec::new();
    for n in playback_notes(score) {
        events.push(PlaybackEvent {
            sample: n.start_sample,
            kind: PlaybackEventKind::NoteOn {
                pitch: n.pitch,
                velocity: n.velocity,
            },
            part_id: n.part_id,
            note_id: n.note_id,
        });
        events.push(PlaybackEvent {
            sample: n.end_sample.max(n.start_sample),
            kind: PlaybackEventKind::NoteOff { pitch: n.pitch },
            part_id: n.part_id,
            note_id: n.note_id,
        });
    }
    events.sort_by_key(|e| {
        let order = match e.kind {
            PlaybackEventKind::NoteOff { .. } => 0u8,
            PlaybackEventKind::NoteOn { .. } => 1u8,
        };
        (
            e.sample.get(),
            order,
            e.kind.pitch(),
            e.part_id.as_u64(),
            e.note_id.as_u64(),
        )
    });
    events
}

impl Score {
    /// 再生ノート列（タイ結合・リピート展開済み）。
    pub fn playback_notes(&self) -> Vec<PlaybackNote> {
        playback_notes(self)
    }
    /// 再生イベント列。
    pub fn playback_events(&self) -> Vec<PlaybackEvent> {
        playback_events(self)
    }
}
