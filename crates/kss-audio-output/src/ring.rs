//! 単一プロデューサ／単一コンシューマのロックフリー・リングバッファ。
//!
//! 容量は 2 の累乗で事前に確保される。スロットは `AtomicU32`
//! （f32 のビット列）であり、プロデューサとコンシューマで共有しながら
//! `unsafe` を使わずに受け渡せる。コールバック側（コンシューマ）は
//! ロックも割当も行わず、空き／蓄積分だけをコピーする。
//!
//! フラッシュ（シーク・停止・音源差し替え時の残響クリア）は
//! プロデューサ主導のハンドシェイクで行う。コンシューマはブロック境界で
//! フラッシュ要求を検知して自身の読み位置をリセットし、要求が
//! 解消されるまでそのブロックを無音で返すため、競合しない。

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

/// 事前確保型 SPSC リングバッファ（サンプル単位、インターリーブ前提）。
pub struct SpscRing {
    slots: Vec<AtomicU32>,
    mask: usize,
    write_pos: AtomicUsize,
    read_pos: AtomicUsize,
    flush_requested: AtomicBool,
    flush_ack: AtomicBool,
}

impl SpscRing {
    /// 容量（サンプル数）を 2 の累乗へ切り上げて確保する。
    pub fn new(capacity_samples: usize) -> Self {
        let cap = capacity_samples.max(2).next_power_of_two();
        let slots = (0..cap).map(|_| AtomicU32::new(0)).collect();
        Self {
            slots,
            mask: cap - 1,
            write_pos: AtomicUsize::new(0),
            read_pos: AtomicUsize::new(0),
            flush_requested: AtomicBool::new(false),
            flush_ack: AtomicBool::new(false),
        }
    }

    /// 容量（サンプル数）。
    pub fn capacity(&self) -> usize {
        self.slots.len()
    }

    /// 蓄積中のサンプル数（コンシューマ未読分）。
    pub fn buffered(&self) -> usize {
        let w = self.write_pos.load(Ordering::Acquire);
        let r = self.read_pos.load(Ordering::Acquire);
        w.saturating_sub(r)
    }

    /// プロデューサ側: 書ける残りサンプル数。
    pub fn writable(&self) -> usize {
        self.capacity() - self.buffered()
    }

    /// プロデューサ側: スライスを可能な範囲だけ書き、書いたサンプル数を返す。
    pub fn push(&self, samples: &[f32]) -> usize {
        let write = self.write_pos.load(Ordering::Relaxed);
        let read = self.read_pos.load(Ordering::Acquire);
        let available = self.capacity() - write.saturating_sub(read);
        let n = available.min(samples.len());
        for (i, s) in samples[..n].iter().enumerate() {
            self.slots[(write + i) & self.mask].store(s.to_bits(), Ordering::Relaxed);
        }
        self.write_pos.store(write + n, Ordering::Release);
        n
    }

    /// コンシューマ側: スライスへ可能な範囲だけ読み、読んだサンプル数を返す。
    /// 不足分は呼び出し側で無音埋めすること。割当はしない。
    pub fn pop(&self, out: &mut [f32]) -> usize {
        if self.flush_requested.load(Ordering::Acquire) {
            self.read_pos.store(0, Ordering::Relaxed);
            self.flush_ack.store(true, Ordering::Release);
            return 0;
        }
        let read = self.read_pos.load(Ordering::Relaxed);
        let write = self.write_pos.load(Ordering::Acquire);
        let available = write.saturating_sub(read);
        let n = available.min(out.len());
        for (i, slot) in out[..n].iter_mut().enumerate() {
            *slot = f32::from_bits(self.slots[(read + i) & self.mask].load(Ordering::Relaxed));
        }
        self.read_pos.store(read + n, Ordering::Release);
        n
    }

    /// プロデューサ側: 蓄積分を破棄する（コンシューマの次ブロックで合意）。
    ///
    /// コンシューマ（cpal コールバック／Null スレッド）が常時稼働して
    /// いる前提。応答がなければタイムアウトして強制的にリセットする。
    pub fn flush(&self) {
        self.flush_requested.store(true, Ordering::Release);
        // コンシューマは次ブロックで合意する。コールバックがブロック境界へ
        // 来ない異常時（ストリーム稼働中は起きない）に備え上限を設ける。
        for _round in 0..4 {
            let mut spins = 0u32;
            while !self.flush_ack.load(Ordering::Acquire) && spins < 200_000 {
                std::hint::spin_loop();
                spins += 1;
            }
            if self.flush_ack.load(Ordering::Acquire) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        self.write_pos.store(0, Ordering::Release);
        self.read_pos.store(0, Ordering::Release);
        self.flush_ack.store(false, Ordering::Release);
        self.flush_requested.store(false, Ordering::Release);
    }
}

impl std::fmt::Debug for SpscRing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpscRing")
            .field("capacity", &self.capacity())
            .field("buffered", &self.buffered())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_pop_roundtrip_and_wrap() {
        let ring = SpscRing::new(8);
        assert_eq!(ring.capacity(), 8);
        assert_eq!(ring.push(&[1.0, 2.0, 3.0]), 3);
        let mut out = [0.0f32; 2];
        assert_eq!(ring.pop(&mut out), 2);
        assert_eq!(out, [1.0, 2.0]);
        // ラップして満杯まで書く。
        assert_eq!(ring.push(&[3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0]), 7);
        assert_eq!(ring.push(&[10.0]), 0);
        let mut all = [0.0f32; 8];
        // 未読の先頭 3.0 と合わせて 8 件（満杯）読み出せる。
        assert_eq!(ring.pop(&mut all), 8);
        assert_eq!(all, [3.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0]);
        assert_eq!(ring.pop(&mut all), 0);
    }

    #[test]
    fn flush_from_producer_discards_buffered() {
        let ring = SpscRing::new(16);
        assert_eq!(ring.push(&[1.0, 2.0, 3.0]), 3);
        // プロデューサの flush とコンシューマの pop を並行に回す。
        let done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                ring.flush();
                done.store(true, Ordering::Release);
            });
            let mut out = [0.0f32; 4];
            while !done.load(Ordering::Acquire) {
                let _ = ring.pop(&mut out);
                std::thread::yield_now();
            }
        });
        assert_eq!(ring.buffered(), 0);
        assert_eq!(ring.push(&[9.0]), 1);
        let mut out = [0.0f32; 1];
        assert_eq!(ring.pop(&mut out), 1);
        assert_eq!(out, [9.0]);
    }
}
