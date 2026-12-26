//! リアルタイム出力へ渡すブロック音源の契約。
//!
//! 音源はポンプスレッドが所有して駆動するため `Send` であること。
//! 実時間コールバックとはリングバッファで分離されており、
//! 音源の処理（エンジンの混合）もコールバックでは行わない。

use kss_core::SamplePos;
use kss_engine::Playback;

/// ポンプスレッド上でブロック単位にレンダする音源。
pub trait BlockSource: Send {
    /// `frames` フレームをインターリーブ出力へ書き込む。
    fn process_block(&mut self, out: &mut [f32], frames: usize) -> Result<(), String>;
    /// 現在位置。
    fn position(&self) -> SamplePos;
    /// 再生中か。
    fn is_playing(&self) -> bool;
    /// ポンプがレンダすべきか（既定は再生中と同義）。
    ///
    /// ライブ試聴音源は、トランスポート停止中でも試聴ノートの
    /// 発音・リリースのためにレンダを続ける必要があるため上書きする。
    /// 公開スナップショットの `playing` は引き続き [`Self::is_playing`] を使う。
    fn needs_render(&self) -> bool {
        self.is_playing()
    }
    /// 再生開始。
    fn play(&mut self);
    /// 停止（位置は保持）。
    fn stop(&mut self);
    /// 位置移動（発音状態もリセットされる）。
    fn seek(&mut self, position: SamplePos);
    /// ループ範囲を設定する。
    fn set_loop(&mut self, range: Option<(SamplePos, SamplePos)>) -> Result<(), String>;
    /// 現在のループ範囲。
    fn loop_range(&self) -> Option<(SamplePos, SamplePos)>;
    /// 出力サンプルレート（Hz）。
    fn sample_rate(&self) -> u32;
    /// 出力チャンネル数。
    fn channels(&self) -> u16;
    /// シーン全体のサンプル長。0 は「終端なし（自動停止しない）」。
    fn total_samples(&self) -> i64;
}

impl BlockSource for Box<dyn BlockSource> {
    fn process_block(&mut self, out: &mut [f32], frames: usize) -> Result<(), String> {
        (**self).process_block(out, frames)
    }

    fn position(&self) -> SamplePos {
        (**self).position()
    }

    fn is_playing(&self) -> bool {
        (**self).is_playing()
    }

    fn needs_render(&self) -> bool {
        (**self).needs_render()
    }

    fn play(&mut self) {
        (**self).play();
    }

    fn stop(&mut self) {
        (**self).stop();
    }

    fn seek(&mut self, position: SamplePos) {
        (**self).seek(position);
    }

    fn set_loop(&mut self, range: Option<(SamplePos, SamplePos)>) -> Result<(), String> {
        (**self).set_loop(range)
    }

    fn loop_range(&self) -> Option<(SamplePos, SamplePos)> {
        (**self).loop_range()
    }

    fn sample_rate(&self) -> u32 {
        (**self).sample_rate()
    }

    fn channels(&self) -> u16 {
        (**self).channels()
    }

    fn total_samples(&self) -> i64 {
        (**self).total_samples()
    }
}

impl BlockSource for Playback {
    fn process_block(&mut self, out: &mut [f32], frames: usize) -> Result<(), String> {
        self.process_block(out, frames).map_err(|e| e.to_string())
    }

    fn position(&self) -> SamplePos {
        Playback::position(self)
    }

    fn is_playing(&self) -> bool {
        self.transport().is_playing()
    }

    fn play(&mut self) {
        Playback::play(self);
    }

    fn stop(&mut self) {
        Playback::stop(self);
    }

    fn seek(&mut self, position: SamplePos) {
        Playback::seek(self, position);
    }

    fn set_loop(&mut self, range: Option<(SamplePos, SamplePos)>) -> Result<(), String> {
        Playback::set_loop(self, range).map_err(|e| e.to_string())
    }

    fn loop_range(&self) -> Option<(SamplePos, SamplePos)> {
        self.transport().loop_range()
    }

    fn sample_rate(&self) -> u32 {
        self.engine().sample_rate()
    }

    fn channels(&self) -> u16 {
        self.engine().channels()
    }

    fn total_samples(&self) -> i64 {
        Playback::total_samples(self)
    }
}
