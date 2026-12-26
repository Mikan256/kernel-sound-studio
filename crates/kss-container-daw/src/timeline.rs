//! マルチトラック・タイムラインとミキサー（ヘッドレス状態）。
//!
//! kss-core の Track / Clip / Region をそのまま UI から操作するための
//! 窓口で、配置・移動・トリム・分割・削除、トラック追加/削除/名前、
//! 音量/パン/ミュート/ソロ、マスターバス、オフライン・ミックスの
//! WAV 書き出しをすべてコマンド（Undo/Redo 対象）または非破壊メディア
//! 取り込みとして提供する。

use std::path::Path;

use kss_core::{Clip, ClipKind, Command, Region, RegionId, SamplePos, Track, TrackId};
use kss_engine::{AudioBuffer, Engine, decode_wav, encode_wav_pcm16};

use crate::{DawState, Result, apply_bit_reduction, err};

/// タイムラインのトラック表示用スナップショット。
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineTrack {
    /// トラック ID。
    pub id: TrackId,
    /// 名前。
    pub name: String,
    /// ミュート。
    pub muted: bool,
    /// ソロ。
    pub solo: bool,
    /// 音量（dB）。
    pub gain_db: f64,
    /// パン（-1..=1）。
    pub pan: f64,
    /// UI で選択中か。
    pub selected: bool,
}

/// タイムラインのリージョン表示用スナップショット。
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineRegion {
    /// リージョン ID。
    pub id: RegionId,
    /// 所属トラック。
    pub track_id: TrackId,
    /// 参照クリップ。
    pub clip_id: kss_core::ClipId,
    /// 名前。
    pub name: String,
    /// タイムライン開始サンプル。
    pub start_sample: i64,
    /// 終端サンプル。
    pub end_sample: i64,
    /// クリップ内オフセット。
    pub offset_samples: i64,
    /// 長さ。
    pub length_samples: u64,
    /// 頭フェード。
    pub fade_in_samples: u64,
    /// 末尾フェード。
    pub fade_out_samples: u64,
    /// UI で選択中か。
    pub selected: bool,
    /// MIDI クリップか（音声でない）。
    pub is_midi: bool,
}

/// リージョンの旧名エイリアス。
pub type RegionSummary = TimelineRegion;

/// タイムライン描画用の矩形（論理座標）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimelineRegionRect {
    /// リージョン ID。
    pub id: RegionId,
    /// 所属トラック。
    pub track_id: TrackId,
    /// 左端 x。
    pub x: f64,
    /// 幅。
    pub width: f64,
}

/// トラック一覧・リージョン一覧から描画矩形を計算する。
/// リージョンは属するトラックの行へ写像され、範囲外は切り詰める。
pub fn layout_timeline(
    tracks: &[TimelineTrack],
    regions: &[TimelineRegion],
    total_samples: i64,
    width: f64,
) -> Vec<TimelineRegionRect> {
    if total_samples <= 0 || width <= 0.0 {
        return Vec::new();
    }
    let span = total_samples as f64;
    let mut out = Vec::new();
    for region in regions {
        if !tracks.iter().any(|t| t.id == region.track_id) {
            continue;
        }
        let start = region.start_sample.clamp(0, total_samples) as f64;
        let end = region.end_sample.clamp(0, total_samples) as f64;
        out.push(TimelineRegionRect {
            id: region.id,
            track_id: region.track_id,
            x: width * (start / span),
            width: (width * ((end - start) / span)).max(1.0),
        });
    }
    out
}

impl DawState {
    /// 選択中のタイムライントラック。
    pub fn selected_track(&self) -> Option<TrackId> {
        self.selected_track
    }

    /// 選択中のタイムラインリージョン。
    pub fn selected_region(&self) -> Option<RegionId> {
        self.selected_region
    }

    /// トラックを選択する（`None` で解除）。
    pub fn select_track(&mut self, id: Option<TrackId>) -> Result<()> {
        if let Some(id) = id
            && self.document().track(id).is_none()
        {
            return Err(format!("track {} not found", id.as_u64()));
        }
        self.selected_track = id;
        Ok(())
    }

    /// リージョンを選択する（`None` で解除）。選択時は所属トラックも選択する。
    pub fn select_region(&mut self, id: Option<RegionId>) -> Result<()> {
        if let Some(id) = id {
            let region = self
                .document()
                .region(id)
                .ok_or_else(|| format!("region {} not found", id.as_u64()))?;
            self.selected_track = Some(region.track_id());
        }
        self.selected_region = id;
        Ok(())
    }

    /// タイムライン用のトラック一覧。
    pub fn timeline_tracks(&self) -> Vec<TimelineTrack> {
        self.document()
            .tracks()
            .map(|t| TimelineTrack {
                id: t.id(),
                name: t.name().to_string(),
                muted: t.muted(),
                solo: t.solo(),
                gain_db: t.gain_db(),
                pan: t.pan(),
                selected: self.selected_track == Some(t.id()),
            })
            .collect()
    }

    /// タイムライン用のリージョン一覧（開始位置→トラック→ID 順）。
    pub fn timeline_regions(&self) -> Vec<TimelineRegion> {
        let doc = self.document();
        let mut regions: Vec<TimelineRegion> = doc
            .regions()
            .map(|r| {
                let is_midi = doc
                    .clip(r.clip_id())
                    .is_some_and(|c| c.kind() == ClipKind::Midi);
                TimelineRegion {
                    id: r.id(),
                    track_id: r.track_id(),
                    clip_id: r.clip_id(),
                    name: r.name().to_string(),
                    start_sample: r.start_sample().get(),
                    end_sample: r.end_sample().get(),
                    offset_samples: r.offset_samples().get(),
                    length_samples: r.length_samples(),
                    fade_in_samples: r.fade_in_samples(),
                    fade_out_samples: r.fade_out_samples(),
                    selected: self.selected_region == Some(r.id()),
                    is_midi,
                }
            })
            .collect();
        regions.sort_by_key(|r| (r.start_sample, r.track_id.as_u64(), r.id.as_u64()));
        regions
    }

    /// タイムラインの全リージョン終端（サンプル）。空なら 0。
    pub fn timeline_end_sample(&self) -> i64 {
        self.document()
            .regions()
            .map(|r| r.end_sample().get().max(0))
            .max()
            .unwrap_or(0)
    }

    /// トラックを追加して選択する。
    pub fn add_track(&mut self, name: impl Into<String>) -> Result<TrackId> {
        let name = name.into();
        let id = self.document().alloc_track_id();
        self.execute(Command::AddTrack(Track::new(id, name)))?;
        self.selected_track = Some(id);
        Ok(id)
    }

    /// トラックを削除する（上のリージョンごと削除、Undo 可能）。
    pub fn delete_track(&mut self, id: TrackId) -> Result<()> {
        self.execute(Command::RemoveTrack(id))?;
        if self.selected_track == Some(id) {
            let next_track = self.document().tracks().next().map(|t| t.id());
            self.selected_track = next_track;
        }
        let region_gone = self
            .selected_region
            .is_some_and(|rid| self.document().region(rid).is_none());
        if region_gone {
            let next_region = self.document().regions().next().map(|r| r.id());
            self.selected_region = next_region;
        }
        Ok(())
    }

    /// トラック名を変更する（Undo 可能）。
    pub fn rename_track(&mut self, id: TrackId, name: impl Into<String>) -> Result<()> {
        let old = self
            .document()
            .track(id)
            .ok_or_else(|| format!("track {} not found", id.as_u64()))?
            .clone();
        let name = name.into();
        self.execute(Command::UpdateTrack {
            id,
            name,
            muted: old.muted(),
            solo: old.solo(),
        })
    }

    /// トラックのミュートを設定する。
    pub fn set_track_muted(&mut self, id: TrackId, muted: bool) -> Result<()> {
        let old = self
            .document()
            .track(id)
            .ok_or_else(|| format!("track {} not found", id.as_u64()))?
            .clone();
        self.execute(Command::UpdateTrack {
            id,
            name: old.name().to_string(),
            muted,
            solo: old.solo(),
        })
    }

    /// トラックのソロを設定する。
    pub fn set_track_solo(&mut self, id: TrackId, solo: bool) -> Result<()> {
        let old = self
            .document()
            .track(id)
            .ok_or_else(|| format!("track {} not found", id.as_u64()))?
            .clone();
        self.execute(Command::UpdateTrack {
            id,
            name: old.name().to_string(),
            muted: old.muted(),
            solo,
        })
    }

    /// トラックの音量（dB）とパンを設定する（Undo 可能）。
    pub fn set_track_mix(&mut self, id: TrackId, gain_db: f64, pan: f64) -> Result<()> {
        self.execute(Command::SetTrackMix { id, gain_db, pan })
    }

    /// マスターバス音量（dB）。
    pub fn master_gain_db(&self) -> f64 {
        self.document().master_gain_db()
    }

    /// マスターバス音量（dB）を設定する（Undo 可能）。
    pub fn set_master_gain(&mut self, gain_db: f64) -> Result<()> {
        self.execute(Command::SetMasterGain { gain_db })
    }

    fn validate_wav_bytes(&self, name: &str, bytes: &[u8]) -> Result<AudioBuffer> {
        let buffer =
            decode_wav(bytes).map_err(|e| format!("{name} は WAV として読み取れません: {e}"))?;
        if buffer.sample_rate() != self.sample_rate() {
            return Err(format!(
                "{name}: sample rate {} does not match document {}",
                buffer.sample_rate(),
                self.sample_rate()
            ));
        }
        if buffer.frames() == 0 {
            return Err(format!("{name}: audio buffer is empty"));
        }
        if buffer.channels() != 1 && buffer.channels() != 2 {
            return Err(format!(
                "{name}: {} channels are not supported (mono/stereo only)",
                buffer.channels()
            ));
        }
        Ok(buffer)
    }

    /// WAV バイト列を指定トラックの指定位置へ配置する（非破壊）。
    #[allow(clippy::too_many_arguments)]
    pub fn import_wav_bytes_into_track(
        &mut self,
        track_id: TrackId,
        name: &str,
        bytes: Vec<u8>,
        source_path: Option<String>,
        start_sample: SamplePos,
    ) -> Result<RegionId> {
        if self.document().track(track_id).is_none() {
            return Err(format!("track {} not found", track_id.as_u64()));
        }
        let buffer = self.validate_wav_bytes(name, &bytes)?;
        if start_sample.get() < 0 {
            return Err("start_sample must be >= 0".into());
        }
        let frames = buffer.frames() as u64;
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
        let clip_id = self.document().alloc_clip_id();
        let region_id = self.document().alloc_region_id();
        self.execute(Command::AddClip(Clip::audio(clip_id, name, media_id)))?;
        let region = Region::new(
            region_id,
            track_id,
            clip_id,
            name,
            start_sample,
            SamplePos::ZERO,
            frames,
            0,
            0,
        )
        .map_err(err)?;
        self.execute(Command::AddRegion(region))?;
        self.selected_region = Some(region_id);
        self.selected_track = Some(track_id);
        Ok(region_id)
    }

    /// WAV ファイルを指定トラックの指定位置へ配置する。
    pub fn import_wav_file_into_track(
        &mut self,
        track_id: TrackId,
        path: &Path,
        start_sample: SamplePos,
    ) -> Result<RegionId> {
        let bytes =
            std::fs::read(path).map_err(|e| format!("{} を読み取れません: {e}", path.display()))?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "audio.wav".into());
        self.import_wav_bytes_into_track(
            track_id,
            &name,
            bytes,
            Some(path.to_string_lossy().into_owned()),
            start_sample,
        )
    }

    /// WAV バイト列を新しいオーディオトラックへ配置する。
    pub fn import_wav_new_track(
        &mut self,
        name: &str,
        bytes: Vec<u8>,
        start_sample: SamplePos,
    ) -> Result<RegionId> {
        // 先にデコード・検証してからトラックを作る（失敗時に空トラックを残さない）。
        self.validate_wav_bytes(name, &bytes)?;
        if start_sample.get() < 0 {
            return Err("start_sample must be >= 0".into());
        }
        let track_name = Path::new(name)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("Audio {}", self.document().track_count() + 1));
        let track_id = self.add_track(track_name)?;
        self.import_wav_bytes_into_track(track_id, name, bytes, None, start_sample)
    }

    /// WAV ファイルを新しいオーディオトラックへ配置する。
    pub fn import_wav_file_new_track(
        &mut self,
        path: &Path,
        start_sample: SamplePos,
    ) -> Result<RegionId> {
        let bytes =
            std::fs::read(path).map_err(|e| format!("{} を読み取れません: {e}", path.display()))?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "audio.wav".into());
        self.validate_wav_bytes(&name, &bytes)?;
        if start_sample.get() < 0 {
            return Err("start_sample must be >= 0".into());
        }
        let track_name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("Audio {}", self.document().track_count() + 1));
        let track_id = self.add_track(track_name)?;
        self.import_wav_bytes_into_track(
            track_id,
            &name,
            bytes,
            Some(path.to_string_lossy().into_owned()),
            start_sample,
        )
    }

    /// リージョンを移動する（水平・別トラックとも Undo 可能）。
    pub fn move_region(
        &mut self,
        id: RegionId,
        track_id: TrackId,
        start_sample: SamplePos,
    ) -> Result<()> {
        self.execute(Command::MoveRegion {
            id,
            track_id,
            start_sample,
        })?;
        self.selected_region = Some(id);
        self.selected_track = Some(track_id);
        Ok(())
    }

    /// リージョンをサンプル数だけ横へ移動する（同じトラック）。
    pub fn nudge_region(&mut self, id: RegionId, delta_samples: i64) -> Result<()> {
        let region = self
            .document()
            .region(id)
            .ok_or_else(|| format!("region {} not found", id.as_u64()))?
            .clone();
        let start = region
            .start_sample()
            .get()
            .saturating_add(delta_samples)
            .max(0);
        self.move_region(id, region.track_id(), SamplePos(start))
    }

    /// リージョンの配置・トリム・フェードを直接更新する（ソース範囲を検証）。
    #[allow(clippy::too_many_arguments)]
    pub fn set_region_bounds(
        &mut self,
        id: RegionId,
        start_sample: SamplePos,
        offset_samples: SamplePos,
        length_samples: u64,
        fade_in_samples: u64,
        fade_out_samples: u64,
    ) -> Result<()> {
        let region = self
            .document()
            .region(id)
            .ok_or_else(|| format!("region {} not found", id.as_u64()))?
            .clone();
        if offset_samples.get() < 0 {
            return Err("offset_samples must be >= 0".into());
        }
        if length_samples == 0 {
            return Err("length_samples must be > 0".into());
        }
        if let Some(ClipKind::Audio { media_id }) =
            self.document().clip(region.clip_id()).map(|c| c.kind())
            && let Some(frames) = self
                .document()
                .media_store()
                .get(media_id)
                .and_then(|r| r.frame_count())
        {
            let end = (offset_samples.get() as u64).saturating_add(length_samples);
            if end > frames {
                return Err(format!(
                    "region range {}..{} exceeds media frames {frames}",
                    offset_samples.get(),
                    end
                ));
            }
        }
        self.execute(Command::UpdateRegion {
            id,
            start_sample,
            offset_samples,
            length_samples,
            fade_in_samples: fade_in_samples.min(length_samples),
            fade_out_samples: fade_out_samples.min(length_samples),
        })?;
        Ok(())
    }

    /// リージョンのクリップ内トリム（オフセットと長さ）を変更する。
    pub fn trim_region(
        &mut self,
        id: RegionId,
        offset_samples: u64,
        length_samples: u64,
    ) -> Result<()> {
        let region = self
            .document()
            .region(id)
            .ok_or_else(|| format!("region {} not found", id.as_u64()))?
            .clone();
        self.set_region_bounds(
            id,
            region.start_sample(),
            SamplePos(offset_samples as i64),
            length_samples,
            region.fade_in_samples(),
            region.fade_out_samples(),
        )
    }

    /// リージョンの終端を指定長へトリムする（頭はそのまま）。
    pub fn trim_region_end(&mut self, id: RegionId, length_samples: u64) -> Result<()> {
        let region = self
            .document()
            .region(id)
            .ok_or_else(|| format!("region {} not found", id.as_u64()))?
            .clone();
        self.set_region_bounds(
            id,
            region.start_sample(),
            region.offset_samples(),
            length_samples,
            region.fade_in_samples(),
            region.fade_out_samples(),
        )
    }

    /// リージョンを指定タイムライン位置で分割する（右側の新 ID を返す）。
    pub fn split_region(&mut self, id: RegionId, at_sample: SamplePos) -> Result<RegionId> {
        let new_id = self.document().alloc_region_id();
        self.execute(Command::SplitRegion {
            id,
            new_region_id: new_id,
            at_sample,
        })?;
        self.selected_region = Some(id);
        Ok(new_id)
    }

    /// リージョンを削除する（Undo 可能）。
    pub fn delete_region(&mut self, id: RegionId) -> Result<()> {
        self.execute(Command::RemoveRegion(id))?;
        if self.selected_region == Some(id) {
            let next_region = self.document().regions().next().map(|r| r.id());
            self.selected_region = next_region;
        }
        Ok(())
    }

    /// 現在のドキュメント（全トラック・マスター・ビット低減設定）を
    /// オフラインでミックスしたバッファを返す。
    ///
    /// ミュート／ソロ、トラック音量／パン、リージョンのトリム／フェード、
    /// マスターバス音量が反映される。長さは全リージョン／MIDI の終端。
    pub fn mix_buffer(&self) -> Result<AudioBuffer> {
        let engine = Engine::from_document(self.document()).map_err(err)?;
        let total = engine.total_samples();
        if total <= 0 {
            return Err("timeline is empty: nothing to mix".into());
        }
        let rendered = engine.render_offline(total as u64).map_err(err)?;
        match self.bit_reduction() {
            Some(params) => apply_bit_reduction(&rendered, &params).map_err(err),
            None => Ok(rendered),
        }
    }

    /// ミックス結果を PCM16 WAV バイト列へ変換する。
    pub fn mix_wav_bytes(&self) -> Result<Vec<u8>> {
        let buffer = self.mix_buffer()?;
        Ok(encode_wav_pcm16(&buffer))
    }

    /// ミックスを WAV ファイルへ原子的に書き出す。
    pub fn export_mix_wav_file(&self, path: &Path) -> Result<AudioBuffer> {
        let buffer = self.mix_buffer()?;
        let bytes = encode_wav_pcm16(&buffer);
        kss_core::fileio::atomic_write(path, &bytes)
            .map_err(|e| format!("{} へ書き出せません: {e}", path.display()))?;
        Ok(buffer)
    }
}
