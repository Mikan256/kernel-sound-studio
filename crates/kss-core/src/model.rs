//! 統一ドキュメントモデル。
//!
//! トラック／クリップ／リージョン／ノート／マーカー／オートメーションは
//! それぞれ固有の ID と版（`version`）を持ち、ドキュメント全体はリビジョンを持つ。
//! エンティティのフィールドはプライベートであり、変更は `command` モジュールの
//! コマンド経由でのみ行う（ADR-0005: 状態の直接書き換えを拡張から行わせない）。
//!
//! 関係の要点:
//! - クリップは内容（オーディオなら [`MediaId`] 参照、MIDI ならノートの入れ物）。
//! - リージョンはクリップをトラック上の時間区間に配置する非破壊的な参照＋パラメータ。
//! - ノートは MIDI クリップに属する。マーカーはティック位置を持つ。
//! - オートメーションレーンはトラックに属し、ポイント列を持つ。

use std::cell::Cell;
use std::collections::BTreeMap;

use crate::error::{CoreError, Result};
use crate::media::{MediaId, MediaStore};
use crate::time::{MicroBpm, SamplePos, SampleRate, TempoMap, TickPos};

macro_rules! id_type {
    ($name:ident, $doc:expr) => {
        #[doc = $doc]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(pub u64);

        impl $name {
            /// 内部の生値を返す（生成はドキュメントのアロケータ経由を推奨）。
            pub const fn as_u64(self) -> u64 {
                self.0
            }
        }
    };
}

id_type!(TrackId, "トラック ID。");
id_type!(ClipId, "クリップ ID。");
id_type!(RegionId, "リージョン ID。");
id_type!(NoteId, "ノート ID。");
id_type!(MarkerId, "マーカー ID。");
id_type!(AutomationLaneId, "オートメーション・レーン ID。");
id_type!(AutomationPointId, "オートメーション・ポイント ID。");

/// トラック。
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    id: TrackId,
    name: String,
    muted: bool,
    solo: bool,
    gain_db: f64,
    pan: f64,
    version: u64,
}

/// トラック音量の下限（dB）。
pub const TRACK_GAIN_DB_MIN: f64 = -96.0;
/// トラック音量の上限（dB）。
pub const TRACK_GAIN_DB_MAX: f64 = 24.0;
/// パンの範囲（-1.0 = 左、0.0 = 中央、+1.0 = 右）。
pub const TRACK_PAN_MIN: f64 = -1.0;
/// パンの上限。
pub const TRACK_PAN_MAX: f64 = 1.0;

/// トラック／マスターのゲイン（dB）とパンを検証する。
pub fn validate_gain_db(gain_db: f64) -> Result<()> {
    if !gain_db.is_finite() || !(TRACK_GAIN_DB_MIN..=TRACK_GAIN_DB_MAX).contains(&gain_db) {
        return Err(CoreError::InvalidInput(format!(
            "gain_db must be finite and in {TRACK_GAIN_DB_MIN}..={TRACK_GAIN_DB_MAX}, got {gain_db}"
        )));
    }
    Ok(())
}

/// パン（-1..=1）を検証する。
pub fn validate_pan(pan: f64) -> Result<()> {
    if !pan.is_finite() || !(TRACK_PAN_MIN..=TRACK_PAN_MAX).contains(&pan) {
        return Err(CoreError::InvalidInput(format!(
            "pan must be finite and in {TRACK_PAN_MIN}..={TRACK_PAN_MAX}, got {pan}"
        )));
    }
    Ok(())
}

impl Track {
    /// 新規トラックを作る（version = 1、ゲイン 0 dB、パン中央）。
    pub fn new(id: TrackId, name: impl Into<String>) -> Self {
        Track {
            id,
            name: name.into(),
            muted: false,
            solo: false,
            gain_db: 0.0,
            pan: 0.0,
            version: 1,
        }
    }
    /// ID。
    pub fn id(&self) -> TrackId {
        self.id
    }
    /// 名前。
    pub fn name(&self) -> &str {
        &self.name
    }
    /// ミュート状態。
    pub fn muted(&self) -> bool {
        self.muted
    }
    /// ソロ状態。
    pub fn solo(&self) -> bool {
        self.solo
    }
    /// トラック音量（dB、0 dB が無変更）。
    pub fn gain_db(&self) -> f64 {
        self.gain_db
    }
    /// トラック音量（dB）の別名。
    pub fn volume_db(&self) -> f64 {
        self.gain_db
    }
    /// パン（-1.0 = 左、0.0 = 中央、+1.0 = 右）。
    pub fn pan(&self) -> f64 {
        self.pan
    }
    /// エンティティ版。コマンド適用ごとに 1 増える。
    pub fn version(&self) -> u64 {
        self.version
    }
    pub(crate) fn set_name(&mut self, name: String) {
        self.name = name;
    }
    pub(crate) fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }
    pub(crate) fn set_solo(&mut self, solo: bool) {
        self.solo = solo;
    }
    pub(crate) fn set_gain_db(&mut self, gain_db: f64) {
        self.gain_db = gain_db;
    }
    pub(crate) fn set_pan(&mut self, pan: f64) {
        self.pan = pan;
    }
    pub(crate) fn set_version(&mut self, version: u64) {
        self.version = version;
    }
}

/// クリップの内容種別。オーディオはメディアストアへのハッシュ参照のみを持つ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipKind {
    /// オーディオクリップ（メディア ID 参照）。
    Audio { media_id: MediaId },
    /// MIDI クリップ（ノートの入れ物）。
    Midi,
}

/// クリップ（内容の器）。
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    id: ClipId,
    name: String,
    kind: ClipKind,
    version: u64,
}

impl Clip {
    /// オーディオクリップを作る（version = 1）。
    pub fn audio(id: ClipId, name: impl Into<String>, media_id: MediaId) -> Self {
        Clip {
            id,
            name: name.into(),
            kind: ClipKind::Audio { media_id },
            version: 1,
        }
    }
    /// MIDI クリップを作る（version = 1）。
    pub fn midi(id: ClipId, name: impl Into<String>) -> Self {
        Clip {
            id,
            name: name.into(),
            kind: ClipKind::Midi,
            version: 1,
        }
    }
    /// ID。
    pub fn id(&self) -> ClipId {
        self.id
    }
    /// 名前。
    pub fn name(&self) -> &str {
        &self.name
    }
    /// 内容種別。
    pub fn kind(&self) -> ClipKind {
        self.kind
    }
    /// エンティティ版。
    pub fn version(&self) -> u64 {
        self.version
    }
    pub(crate) fn set_name(&mut self, name: String) {
        self.name = name;
    }
    pub(crate) fn set_kind(&mut self, kind: ClipKind) {
        self.kind = kind;
    }
    pub(crate) fn set_version(&mut self, version: u64) {
        self.version = version;
    }
}

/// リージョン: クリップをトラック上の区間へ配置する非破壊参照。
#[derive(Debug, Clone, PartialEq)]
pub struct Region {
    id: RegionId,
    track_id: TrackId,
    clip_id: ClipId,
    name: String,
    start_sample: SamplePos,
    offset_samples: SamplePos,
    length_samples: u64,
    fade_in_samples: u64,
    fade_out_samples: u64,
    version: u64,
}

impl Region {
    /// リージョンを作る。長さは正、オフセットは 0 以上、各フェードは
    /// 長さ以下でなければならない。
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: RegionId,
        track_id: TrackId,
        clip_id: ClipId,
        name: impl Into<String>,
        start_sample: SamplePos,
        offset_samples: SamplePos,
        length_samples: u64,
        fade_in_samples: u64,
        fade_out_samples: u64,
    ) -> Result<Self> {
        validate_region_params(
            offset_samples,
            length_samples,
            fade_in_samples,
            fade_out_samples,
        )?;
        Ok(Region {
            id,
            track_id,
            clip_id,
            name: name.into(),
            start_sample,
            offset_samples,
            length_samples,
            fade_in_samples,
            fade_out_samples,
            version: 1,
        })
    }

    /// ID。
    pub fn id(&self) -> RegionId {
        self.id
    }
    /// 配置先トラック。
    pub fn track_id(&self) -> TrackId {
        self.track_id
    }
    /// 参照するクリップ。
    pub fn clip_id(&self) -> ClipId {
        self.clip_id
    }
    /// 名前。
    pub fn name(&self) -> &str {
        &self.name
    }
    /// タイムライン上の開始サンプル。
    pub fn start_sample(&self) -> SamplePos {
        self.start_sample
    }
    /// クリップ内オフセット（非破壊トリム）。
    pub fn offset_samples(&self) -> SamplePos {
        self.offset_samples
    }
    /// 区間長（サンプル、正）。
    pub fn length_samples(&self) -> u64 {
        self.length_samples
    }
    /// 頭フェード長（サンプル）。
    pub fn fade_in_samples(&self) -> u64 {
        self.fade_in_samples
    }
    /// 末尾フェード長（サンプル）。
    pub fn fade_out_samples(&self) -> u64 {
        self.fade_out_samples
    }
    /// 終端サンプル（start + length）。
    pub fn end_sample(&self) -> SamplePos {
        SamplePos(
            self.start_sample
                .get()
                .saturating_add(self.length_samples as i64),
        )
    }
    /// エンティティ版。
    pub fn version(&self) -> u64 {
        self.version
    }
    pub(crate) fn set_name(&mut self, name: String) {
        self.name = name;
    }
    pub(crate) fn set_start_sample(&mut self, v: SamplePos) {
        self.start_sample = v;
    }
    pub(crate) fn set_offset_samples(&mut self, v: SamplePos) {
        self.offset_samples = v;
    }
    pub(crate) fn set_length_samples(&mut self, v: u64) {
        self.length_samples = v;
    }
    pub(crate) fn set_fade_in_samples(&mut self, v: u64) {
        self.fade_in_samples = v;
    }
    pub(crate) fn set_fade_out_samples(&mut self, v: u64) {
        self.fade_out_samples = v;
    }
    pub(crate) fn set_version(&mut self, version: u64) {
        self.version = version;
    }
}

pub(crate) fn validate_region_params(
    offset_samples: SamplePos,
    length_samples: u64,
    fade_in_samples: u64,
    fade_out_samples: u64,
) -> Result<()> {
    if offset_samples.get() < 0 {
        return Err(CoreError::InvalidRegion(format!(
            "offset_samples must be >= 0, got {}",
            offset_samples.get()
        )));
    }
    if length_samples == 0 {
        return Err(CoreError::InvalidRegion(
            "length_samples must be > 0".into(),
        ));
    }
    if fade_in_samples > length_samples {
        return Err(CoreError::InvalidRegion(format!(
            "fade_in_samples {fade_in_samples} exceeds length {length_samples}"
        )));
    }
    if fade_out_samples > length_samples {
        return Err(CoreError::InvalidRegion(format!(
            "fade_out_samples {fade_out_samples} exceeds length {length_samples}"
        )));
    }
    Ok(())
}

/// MIDI ノート。
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    id: NoteId,
    clip_id: ClipId,
    start_tick: TickPos,
    length_ticks: u64,
    pitch: u8,
    velocity: u8,
    version: u64,
}

impl Note {
    /// ノートを作る。長さは正、`pitch` は 0..=127、`velocity` は 1..=127。
    pub fn new(
        id: NoteId,
        clip_id: ClipId,
        start_tick: TickPos,
        length_ticks: u64,
        pitch: u8,
        velocity: u8,
    ) -> Result<Self> {
        validate_note_params(length_ticks, pitch, velocity)?;
        Ok(Note {
            id,
            clip_id,
            start_tick,
            length_ticks,
            pitch,
            velocity,
            version: 1,
        })
    }
    /// ID。
    pub fn id(&self) -> NoteId {
        self.id
    }
    /// 所属クリップ。
    pub fn clip_id(&self) -> ClipId {
        self.clip_id
    }
    /// 開始ティック。
    pub fn start_tick(&self) -> TickPos {
        self.start_tick
    }
    /// 長さ（ティック、正）。
    pub fn length_ticks(&self) -> u64 {
        self.length_ticks
    }
    /// 音高（MIDI ノート番号 0..=127）。
    pub fn pitch(&self) -> u8 {
        self.pitch
    }
    /// ベロシティ（1..=127）。
    pub fn velocity(&self) -> u8 {
        self.velocity
    }
    /// エンティティ版。
    pub fn version(&self) -> u64 {
        self.version
    }
    pub(crate) fn set_start_tick(&mut self, v: TickPos) {
        self.start_tick = v;
    }
    pub(crate) fn set_length_ticks(&mut self, v: u64) {
        self.length_ticks = v;
    }
    pub(crate) fn set_pitch(&mut self, v: u8) {
        self.pitch = v;
    }
    pub(crate) fn set_velocity(&mut self, v: u8) {
        self.velocity = v;
    }
    pub(crate) fn set_version(&mut self, version: u64) {
        self.version = version;
    }
}

pub(crate) fn validate_note_params(length_ticks: u64, pitch: u8, velocity: u8) -> Result<()> {
    if length_ticks == 0 {
        return Err(CoreError::InvalidNote("length_ticks must be > 0".into()));
    }
    // pitch は u8 なので上限 255 しか来ない。MIDI 範囲のみを検証する。
    if pitch > 127 {
        return Err(CoreError::InvalidNote(format!(
            "pitch must be in 0..=127, got {pitch}"
        )));
    }
    if velocity == 0 || velocity > 127 {
        return Err(CoreError::InvalidNote(format!(
            "velocity must be in 1..=127, got {velocity}"
        )));
    }
    Ok(())
}

/// マーカー（ティック位置の名前付き点）。
#[derive(Debug, Clone, PartialEq)]
pub struct Marker {
    id: MarkerId,
    name: String,
    tick: TickPos,
    version: u64,
}

impl Marker {
    /// マーカーを作る（version = 1）。
    pub fn new(id: MarkerId, name: impl Into<String>, tick: TickPos) -> Self {
        Marker {
            id,
            name: name.into(),
            tick,
            version: 1,
        }
    }
    /// ID。
    pub fn id(&self) -> MarkerId {
        self.id
    }
    /// 名前。
    pub fn name(&self) -> &str {
        &self.name
    }
    /// ティック位置（テンポ非依存の音楽位置）。
    pub fn tick(&self) -> TickPos {
        self.tick
    }
    /// エンティティ版。
    pub fn version(&self) -> u64 {
        self.version
    }
    pub(crate) fn set_name(&mut self, name: String) {
        self.name = name;
    }
    pub(crate) fn set_tick(&mut self, v: TickPos) {
        self.tick = v;
    }
    pub(crate) fn set_version(&mut self, version: u64) {
        self.version = version;
    }
}

/// オートメーション・ポイント。
#[derive(Debug, Clone, PartialEq)]
pub struct AutomationPoint {
    id: AutomationPointId,
    tick: TickPos,
    value: f64,
    version: u64,
}

impl AutomationPoint {
    /// ポイントを作る。値は有限でなければならない（version = 1）。
    pub fn new(id: AutomationPointId, tick: TickPos, value: f64) -> Result<Self> {
        validate_automation_value(value)?;
        Ok(AutomationPoint {
            id,
            tick,
            value,
            version: 1,
        })
    }
    /// ID。
    pub fn id(&self) -> AutomationPointId {
        self.id
    }
    /// ティック位置。
    pub fn tick(&self) -> TickPos {
        self.tick
    }
    /// 値（有限）。
    pub fn value(&self) -> f64 {
        self.value
    }
    /// エンティティ版。
    pub fn version(&self) -> u64 {
        self.version
    }
    pub(crate) fn set_tick(&mut self, v: TickPos) {
        self.tick = v;
    }
    pub(crate) fn set_value(&mut self, v: f64) {
        self.value = v;
    }
    pub(crate) fn set_version(&mut self, version: u64) {
        self.version = version;
    }
}

pub(crate) fn validate_automation_value(value: f64) -> Result<()> {
    if !value.is_finite() {
        return Err(CoreError::InvalidAutomation(format!(
            "automation value must be finite, got {value}"
        )));
    }
    Ok(())
}

/// オートメーション・レーン（トラック＋パラメータへのポイント列）。
#[derive(Debug, Clone, PartialEq)]
pub struct AutomationLane {
    id: AutomationLaneId,
    track_id: TrackId,
    parameter: String,
    points: Vec<AutomationPoint>,
    version: u64,
}

impl AutomationLane {
    /// レーンを作る。パラメータ名は空でないこと。ポイントはティック順に正規化され、
    /// ポイント ID の重複は不正。
    pub fn new(
        id: AutomationLaneId,
        track_id: TrackId,
        parameter: impl Into<String>,
        points: Vec<AutomationPoint>,
    ) -> Result<Self> {
        let parameter = parameter.into();
        if parameter.is_empty() {
            return Err(CoreError::InvalidAutomation(
                "parameter must not be empty".into(),
            ));
        }
        let mut lane = AutomationLane {
            id,
            track_id,
            parameter,
            points,
            version: 1,
        };
        lane.sort_points()?;
        Ok(lane)
    }
    /// ID。
    pub fn id(&self) -> AutomationLaneId {
        self.id
    }
    /// 対象トラック。
    pub fn track_id(&self) -> TrackId {
        self.track_id
    }
    /// 対象パラメータ名（例: `"gain_db"`, `"pan"`）。
    pub fn parameter(&self) -> &str {
        &self.parameter
    }
    /// ポイント列（ティック順）。
    pub fn points(&self) -> &[AutomationPoint] {
        &self.points
    }
    /// ポイントを ID で引く。
    pub fn point(&self, id: AutomationPointId) -> Option<&AutomationPoint> {
        self.points.iter().find(|p| p.id == id)
    }
    /// エンティティ版。
    pub fn version(&self) -> u64 {
        self.version
    }
    pub(crate) fn set_version(&mut self, version: u64) {
        self.version = version;
    }
    pub(crate) fn points_mut(&mut self) -> &mut Vec<AutomationPoint> {
        &mut self.points
    }
    /// ティック順（同一ティックは ID 順）に並べ替え、ID 重複を検出する。
    pub(crate) fn sort_points(&mut self) -> Result<()> {
        self.points.sort_by(|a, b| {
            a.tick
                .get()
                .cmp(&b.tick.get())
                .then_with(|| a.id.as_u64().cmp(&b.id.as_u64()))
        });
        // ID 重複は隣接でなくても検出するため全件確認する。
        for (i, p) in self.points.iter().enumerate() {
            if self.points[i + 1..].iter().any(|q| q.id == p.id) {
                return Err(CoreError::DuplicateId(format!(
                    "automation point {} duplicated in lane {}",
                    p.id.as_u64(),
                    self.id.as_u64()
                )));
            }
        }
        Ok(())
    }
}

/// ドキュメント。メディアストア、テンポマップ、各エンティティ集合と版カウンタ を持つ。
///
/// メディアの取り込み（[`Document::import_media`]）はアンドゥ対象外（原本は不変で
/// append-only）であり、ドキュメント・リビジョンも進めない。エンティティの変更は
/// すべて `command::History` 経由で行い、その都度リビジョンと対象エンティティ版が進む。
#[derive(Debug)]
pub struct Document {
    title: String,
    revision: u64,
    tempo_map: TempoMap,
    master_gain_db: f64,
    media_store: MediaStore,
    tracks: BTreeMap<TrackId, Track>,
    clips: BTreeMap<ClipId, Clip>,
    regions: BTreeMap<RegionId, Region>,
    notes: BTreeMap<NoteId, Note>,
    markers: BTreeMap<MarkerId, Marker>,
    lanes: BTreeMap<AutomationLaneId, AutomationLane>,
    // ID アロケータはドキュメント状態（リビジョン）とはみなさず、共有参照からも
    // 採番できるよう Cell で保持する。採番だけでは可観測状態は変わらない。
    next_track: Cell<u64>,
    next_clip: Cell<u64>,
    next_region: Cell<u64>,
    next_note: Cell<u64>,
    next_marker: Cell<u64>,
    next_lane: Cell<u64>,
    next_point: Cell<u64>,
}

impl Document {
    /// テンポマップ付きでドキュメントを作る（リビジョン 0）。
    pub fn new(title: impl Into<String>, tempo_map: TempoMap) -> Self {
        Document {
            title: title.into(),
            revision: 0,
            tempo_map,
            master_gain_db: 0.0,
            media_store: MediaStore::new(),
            tracks: BTreeMap::new(),
            clips: BTreeMap::new(),
            regions: BTreeMap::new(),
            notes: BTreeMap::new(),
            markers: BTreeMap::new(),
            lanes: BTreeMap::new(),
            next_track: Cell::new(1),
            next_clip: Cell::new(1),
            next_region: Cell::new(1),
            next_note: Cell::new(1),
            next_marker: Cell::new(1),
            next_lane: Cell::new(1),
            next_point: Cell::new(1),
        }
    }

    /// サンプルレートと初期テンポから作る簡易コンストラクタ。
    pub fn with_tempo(
        title: impl Into<String>,
        sample_rate: SampleRate,
        initial_bpm: MicroBpm,
    ) -> Self {
        Self::new(title, TempoMap::new(sample_rate, initial_bpm))
    }

    /// タイトル。
    pub fn title(&self) -> &str {
        &self.title
    }
    /// ドキュメント・リビジョン。コマンド適用・Undo・Redo のたびに 1 進む。
    pub fn revision(&self) -> u64 {
        self.revision
    }
    /// テンポマップ。
    pub fn tempo_map(&self) -> &TempoMap {
        &self.tempo_map
    }
    /// マスターバス音量（dB、0 dB が無変更）。
    pub fn master_gain_db(&self) -> f64 {
        self.master_gain_db
    }
    /// メディアストア。
    pub fn media_store(&self) -> &MediaStore {
        &self.media_store
    }

    /// メディアを取り込む（非破壊・append-only、アンドゥ対象外、リビジョン不変）。
    pub fn import_media(
        &mut self,
        original_name: impl Into<String>,
        bytes: Vec<u8>,
        sample_rate: Option<u32>,
        channels: u16,
        frame_count: Option<u64>,
    ) -> Result<MediaId> {
        self.media_store
            .import_bytes(original_name, bytes, sample_rate, channels, frame_count)
    }

    /// ファイルを取り込む（非破壊・アンドゥ対象外）。
    pub fn import_media_file(&mut self, path: &std::path::Path) -> Result<MediaId> {
        self.media_store.import_file(path)
    }

    /// 取り込み元パス付きでメディアを取り込む（非破壊・アンドゥ対象外）。
    /// ファイルダイアログで選んだ WAV をデコード済みメタデータと一緒に取り込む用。
    pub fn import_media_with_source(
        &mut self,
        source_path: Option<String>,
        original_name: impl Into<String>,
        bytes: Vec<u8>,
        sample_rate: Option<u32>,
        channels: u16,
        frame_count: Option<u64>,
    ) -> Result<MediaId> {
        self.media_store.import_bytes_with_source(
            source_path,
            original_name,
            bytes,
            sample_rate,
            channels,
            frame_count,
        )
    }

    // ---- ID アロケータ（単調増加、取り消し後も再利用しない） ----

    fn alloc(counter: &Cell<u64>) -> u64 {
        let id = counter.get();
        counter.set(counter.get().saturating_add(1));
        id
    }
    /// 新しいトラック ID を割り当てる。
    pub fn alloc_track_id(&self) -> TrackId {
        TrackId(Self::alloc(&self.next_track))
    }
    /// 新しいクリップ ID を割り当てる。
    pub fn alloc_clip_id(&self) -> ClipId {
        ClipId(Self::alloc(&self.next_clip))
    }
    /// 新しいリージョン ID を割り当てる。
    pub fn alloc_region_id(&self) -> RegionId {
        RegionId(Self::alloc(&self.next_region))
    }
    /// 新しいノート ID を割り当てる。
    pub fn alloc_note_id(&self) -> NoteId {
        NoteId(Self::alloc(&self.next_note))
    }
    /// 新しいマーカー ID を割り当てる。
    pub fn alloc_marker_id(&self) -> MarkerId {
        MarkerId(Self::alloc(&self.next_marker))
    }
    /// 新しいオートメーション・レーン ID を割り当てる。
    pub fn alloc_lane_id(&self) -> AutomationLaneId {
        AutomationLaneId(Self::alloc(&self.next_lane))
    }
    /// 新しいオートメーション・ポイント ID を割り当てる。
    pub fn alloc_point_id(&self) -> AutomationPointId {
        AutomationPointId(Self::alloc(&self.next_point))
    }

    // ---- 参照取得 ----

    /// トラックを引く。
    pub fn track(&self, id: TrackId) -> Option<&Track> {
        self.tracks.get(&id)
    }
    /// クリップを引く。
    pub fn clip(&self, id: ClipId) -> Option<&Clip> {
        self.clips.get(&id)
    }
    /// リージョンを引く。
    pub fn region(&self, id: RegionId) -> Option<&Region> {
        self.regions.get(&id)
    }
    /// ノートを引く。
    pub fn note(&self, id: NoteId) -> Option<&Note> {
        self.notes.get(&id)
    }
    /// マーカーを引く。
    pub fn marker(&self, id: MarkerId) -> Option<&Marker> {
        self.markers.get(&id)
    }
    /// レーンを引く。
    pub fn lane(&self, id: AutomationLaneId) -> Option<&AutomationLane> {
        self.lanes.get(&id)
    }

    /// 全トラック（ID 順）。
    pub fn tracks(&self) -> impl Iterator<Item = &Track> {
        self.tracks.values()
    }
    /// 全クリップ（ID 順）。
    pub fn clips(&self) -> impl Iterator<Item = &Clip> {
        self.clips.values()
    }
    /// 全リージョン（ID 順）。
    pub fn regions(&self) -> impl Iterator<Item = &Region> {
        self.regions.values()
    }
    /// 全ノート（ID 順）。
    pub fn notes(&self) -> impl Iterator<Item = &Note> {
        self.notes.values()
    }
    /// 全マーカー（ID 順）。
    pub fn markers(&self) -> impl Iterator<Item = &Marker> {
        self.markers.values()
    }
    /// 全レーン（ID 順）。
    pub fn lanes(&self) -> impl Iterator<Item = &AutomationLane> {
        self.lanes.values()
    }

    /// トラック上のリージョン（ID 順）。
    pub fn regions_on_track(&self, track_id: TrackId) -> Vec<&Region> {
        self.regions
            .values()
            .filter(|r| r.track_id == track_id)
            .collect()
    }
    /// クリップ上のリージョン（ID 順）。
    pub fn regions_of_clip(&self, clip_id: ClipId) -> Vec<&Region> {
        self.regions
            .values()
            .filter(|r| r.clip_id == clip_id)
            .collect()
    }
    /// クリップ内のノート（ID 順）。
    pub fn notes_in_clip(&self, clip_id: ClipId) -> Vec<&Note> {
        self.notes
            .values()
            .filter(|n| n.clip_id == clip_id)
            .collect()
    }
    /// トラックのレーン（ID 順）。
    pub fn lanes_on_track(&self, track_id: TrackId) -> Vec<&AutomationLane> {
        self.lanes
            .values()
            .filter(|l| l.track_id == track_id)
            .collect()
    }
    /// マーカーをティック順（同位置は ID 順）に返す。
    pub fn markers_by_tick(&self) -> Vec<&Marker> {
        let mut v: Vec<&Marker> = self.markers.values().collect();
        v.sort_by(|a, b| {
            a.tick
                .get()
                .cmp(&b.tick.get())
                .then_with(|| a.id.as_u64().cmp(&b.id.as_u64()))
        });
        v
    }

    /// トラック数。
    pub fn track_count(&self) -> usize {
        self.tracks.len()
    }
    /// クリップ数。
    pub fn clip_count(&self) -> usize {
        self.clips.len()
    }
    /// リージョン数。
    pub fn region_count(&self) -> usize {
        self.regions.len()
    }
    /// ノート数。
    pub fn note_count(&self) -> usize {
        self.notes.len()
    }
    /// マーカー数。
    pub fn marker_count(&self) -> usize {
        self.markers.len()
    }
    /// レーン数。
    pub fn lane_count(&self) -> usize {
        self.lanes.len()
    }

    // ---- コマンド基盤用（クレート内のみ） ----

    /// プロジェクト復元専用: リビジョンとテンポマップを持つ空ドキュメントを作る。
    /// エンティティは `insert_*` で詰め、最後に [`Self::reset_allocators_above_max`] を呼ぶ。
    pub(crate) fn new_restored(title: String, revision: u64, tempo_map: TempoMap) -> Self {
        Document {
            title,
            revision,
            tempo_map,
            master_gain_db: 0.0,
            media_store: MediaStore::new(),
            tracks: BTreeMap::new(),
            clips: BTreeMap::new(),
            regions: BTreeMap::new(),
            notes: BTreeMap::new(),
            markers: BTreeMap::new(),
            lanes: BTreeMap::new(),
            next_track: Cell::new(1),
            next_clip: Cell::new(1),
            next_region: Cell::new(1),
            next_note: Cell::new(1),
            next_marker: Cell::new(1),
            next_lane: Cell::new(1),
            next_point: Cell::new(1),
        }
    }

    pub(crate) fn media_store_mut(&mut self) -> &mut MediaStore {
        &mut self.media_store
    }

    /// ID アロケータを既存エンティティの最大値より後ろへ戻す（復元専用）。
    pub(crate) fn reset_allocators_above_max(&mut self) {
        fn bump(next: &Cell<u64>, max: u64) {
            next.set(max.saturating_add(1).max(1));
        }
        bump(
            &self.next_track,
            self.tracks.keys().map(|k| k.as_u64()).max().unwrap_or(0),
        );
        bump(
            &self.next_clip,
            self.clips.keys().map(|k| k.as_u64()).max().unwrap_or(0),
        );
        bump(
            &self.next_region,
            self.regions.keys().map(|k| k.as_u64()).max().unwrap_or(0),
        );
        bump(
            &self.next_note,
            self.notes.keys().map(|k| k.as_u64()).max().unwrap_or(0),
        );
        bump(
            &self.next_marker,
            self.markers.keys().map(|k| k.as_u64()).max().unwrap_or(0),
        );
        bump(
            &self.next_lane,
            self.lanes.keys().map(|k| k.as_u64()).max().unwrap_or(0),
        );
        let max_point = self
            .lanes
            .values()
            .flat_map(|l| l.points().iter().map(|p| p.id().as_u64()))
            .max()
            .unwrap_or(0);
        bump(&self.next_point, max_point);
    }

    pub(crate) fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }
    pub(crate) fn set_tempo_map(&mut self, map: TempoMap) {
        self.tempo_map = map;
    }
    pub(crate) fn set_master_gain_db(&mut self, gain_db: f64) {
        self.master_gain_db = gain_db;
    }
    pub(crate) fn insert_track(&mut self, t: Track) {
        self.tracks.insert(t.id, t);
    }
    pub(crate) fn remove_track_raw(&mut self, id: TrackId) {
        self.tracks.remove(&id);
    }
    pub(crate) fn insert_clip(&mut self, c: Clip) {
        self.clips.insert(c.id, c);
    }
    pub(crate) fn remove_clip_raw(&mut self, id: ClipId) {
        self.clips.remove(&id);
    }
    pub(crate) fn insert_region(&mut self, r: Region) {
        self.regions.insert(r.id, r);
    }
    pub(crate) fn remove_region_raw(&mut self, id: RegionId) {
        self.regions.remove(&id);
    }
    pub(crate) fn insert_note(&mut self, n: Note) {
        self.notes.insert(n.id, n);
    }
    pub(crate) fn remove_note_raw(&mut self, id: NoteId) {
        self.notes.remove(&id);
    }
    pub(crate) fn insert_marker(&mut self, m: Marker) {
        self.markers.insert(m.id, m);
    }
    pub(crate) fn remove_marker_raw(&mut self, id: MarkerId) {
        self.markers.remove(&id);
    }
    pub(crate) fn insert_lane(&mut self, l: AutomationLane) {
        self.lanes.insert(l.id, l);
    }
    pub(crate) fn remove_lane_raw(&mut self, id: AutomationLaneId) {
        self.lanes.remove(&id);
    }
    pub(crate) fn regions_map(&self) -> &BTreeMap<RegionId, Region> {
        &self.regions
    }
    pub(crate) fn notes_map(&self) -> &BTreeMap<NoteId, Note> {
        &self.notes
    }
    pub(crate) fn lanes_map(&self) -> &BTreeMap<AutomationLaneId, AutomationLane> {
        &self.lanes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocators_are_monotonic() {
        let doc = Document::with_tempo(
            "t",
            SampleRate::new(48_000).unwrap(),
            MicroBpm::from_bpm_f64(120.0).unwrap(),
        );
        assert_eq!(doc.alloc_track_id().as_u64(), 1);
        assert_eq!(doc.alloc_track_id().as_u64(), 2);
        assert_eq!(doc.alloc_note_id().as_u64(), 1);
        assert_eq!(doc.revision(), 0);
    }

    #[test]
    fn entity_validation() {
        assert!(Note::new(NoteId(1), ClipId(1), TickPos(0), 0, 60, 100).is_err());
        assert!(Note::new(NoteId(1), ClipId(1), TickPos(0), 10, 200, 100).is_err());
        assert!(Note::new(NoteId(1), ClipId(1), TickPos(0), 10, 60, 0).is_err());
        assert!(Note::new(NoteId(1), ClipId(1), TickPos(0), 10, 60, 200).is_err());
        assert!(
            Region::new(
                RegionId(1),
                TrackId(1),
                ClipId(1),
                "r",
                SamplePos(0),
                SamplePos(-1),
                100,
                0,
                0
            )
            .is_err()
        );
        assert!(
            Region::new(
                RegionId(1),
                TrackId(1),
                ClipId(1),
                "r",
                SamplePos(0),
                SamplePos(0),
                0,
                0,
                0
            )
            .is_err()
        );
        assert!(
            Region::new(
                RegionId(1),
                TrackId(1),
                ClipId(1),
                "r",
                SamplePos(0),
                SamplePos(0),
                100,
                101,
                0
            )
            .is_err()
        );
        assert!(AutomationPoint::new(AutomationPointId(1), TickPos(0), f64::NAN).is_err());
        assert!(AutomationLane::new(AutomationLaneId(1), TrackId(1), "", vec![]).is_err());
    }

    #[test]
    fn lane_points_sorted_and_unique() {
        let p2 = AutomationPoint::new(AutomationPointId(2), TickPos(960), 0.5).unwrap();
        let p1 = AutomationPoint::new(AutomationPointId(1), TickPos(0), 0.0).unwrap();
        let lane =
            AutomationLane::new(AutomationLaneId(1), TrackId(1), "gain", vec![p2, p1]).unwrap();
        assert_eq!(lane.points()[0].id().as_u64(), 1);
        let dup = AutomationPoint::new(AutomationPointId(1), TickPos(100), 1.0).unwrap();
        let p1b = AutomationPoint::new(AutomationPointId(1), TickPos(0), 0.0).unwrap();
        assert!(
            AutomationLane::new(AutomationLaneId(1), TrackId(1), "gain", vec![p1b, dup]).is_err()
        );
    }
}
