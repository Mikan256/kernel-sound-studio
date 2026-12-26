//! 非破壊メディアストア（ハッシュ検証付き）。
//!
//! 原本バイト列は登録後に決して書き換えられない、削除 API も持たない。
//! トリム・フェード・配置はドキュメント側のリージョン（参照＋パラメータ）で表現する。
//! 同一内容は内容ハッシュで重複排除され、同一 `MediaId` が返る。

use std::fmt;
use std::ops::Range;
use std::path::Path;

use crate::error::{CoreError, Result};
use crate::hash::{sha256, to_hex};

/// 内容ハッシュ（SHA-256）によるメディア識別子。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MediaId([u8; 32]);

impl MediaId {
    /// 生のダイジェストを返す。
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// 64 文字の小文字 16 進表現。
    pub fn to_hex(&self) -> String {
        to_hex(&self.0)
    }

    /// 16 進文字列から復元する。64 文字の 16 進でない場合は `InvalidInput`。
    pub fn parse_hex(s: &str) -> Result<Self> {
        let bytes = s.as_bytes();
        if bytes.len() != 64 {
            return Err(CoreError::InvalidInput(format!(
                "media id hex must be 64 chars, got {}",
                bytes.len()
            )));
        }
        let mut out = [0u8; 32];
        for i in 0..32 {
            let hi = hex_val(bytes[i * 2])?;
            let lo = hex_val(bytes[i * 2 + 1])?;
            out[i] = (hi << 4) | lo;
        }
        Ok(MediaId(out))
    }

    fn from_digest(digest: [u8; 32]) -> Self {
        MediaId(digest)
    }
}

fn hex_val(b: u8) -> Result<u8> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(CoreError::InvalidInput(format!(
            "invalid hex digit: {}",
            b as char
        ))),
    }
}

impl fmt::Display for MediaId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// 登録メディアのメタデータ（原本バイト列そのものは保持されない公開面は持たない）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaRecord {
    id: MediaId,
    original_name: String,
    /// 取り込み元のパス表示（ファイルから取り込んだ場合のみ）。
    /// プロジェクト保存時の外部ファイル解決の手がかりに使う。
    source_path: Option<String>,
    sample_rate: Option<u32>,
    channels: u16,
    frame_count: Option<u64>,
    byte_len: u64,
}

impl MediaRecord {
    /// メディア ID。
    pub fn id(&self) -> MediaId {
        self.id
    }
    /// 登録時に与えた原本の名前に着（ファイル名など）。重複登録では先に登録されたものを保持する。
    pub fn original_name(&self) -> &str {
        &self.original_name
    }
    /// サンプルレート（不明なら `None`）。
    pub fn sample_rate(&self) -> Option<u32> {
        self.sample_rate
    }
    /// チャンネル数（不明なら 0）。
    pub fn channels(&self) -> u16 {
        self.channels
    }
    /// フレーム数（コデック解析結果。取り込み側が与えた場合のみ）。
    pub fn frame_count(&self) -> Option<u64> {
        self.frame_count
    }
    /// 原本バイト列の長さ。
    pub fn byte_len(&self) -> u64 {
        self.byte_len
    }
    /// 取り込み元パス（ファイル取り込み時のみ）。バイト列から取り込んだ場合は `None`。
    pub fn source_path(&self) -> Option<&str> {
        self.source_path.as_deref()
    }
}

#[derive(Debug, Clone)]
struct StoredMedia {
    record: MediaRecord,
    bytes: Vec<u8>,
}

/// ハッシュ付き非破壊メディアストア。
///
/// 上書き・削除の API は意図的に存在しない。原データの参照はイミュータブルであり、
/// 編集は常に参照側（リージョン）で行う。
#[derive(Debug, Default)]
pub struct MediaStore {
    entries: std::collections::BTreeMap<MediaId, StoredMedia>,
}

impl MediaStore {
    /// 空のストアを作成する。
    pub fn new() -> Self {
        Self::default()
    }

    /// 登録済みメディア数。
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// 空かどうか。
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// ID が存在するか。
    pub fn contains(&self, id: MediaId) -> bool {
        self.entries.contains_key(&id)
    }

    /// 登録済み ID をすべて返す（ID 順）。
    pub fn ids(&self) -> impl Iterator<Item = MediaId> + '_ {
        self.entries.keys().copied()
    }

    /// レコード（メタデータ）を返す。
    pub fn get(&self, id: MediaId) -> Option<&MediaRecord> {
        self.entries.get(&id).map(|e| &e.record)
    }

    /// 原本バイト列全体（読み取り専用参照）。
    pub fn bytes(&self, id: MediaId) -> Option<&[u8]> {
        self.entries.get(&id).map(|e| e.bytes.as_slice())
    }

    /// 原本バイト列の部分範囲をコピーせず参照で返す。範囲外なら `InvalidInput`。
    /// これによる読み取りはストアを変更しない。
    pub fn read_range(&self, id: MediaId, range: Range<usize>) -> Result<&[u8]> {
        let entry = self.entries.get(&id).ok_or(CoreError::MediaNotFound(id))?;
        if range.start > range.end || range.end > entry.bytes.len() {
            return Err(CoreError::InvalidInput(format!(
                "byte range {}..{} out of bounds for {} bytes",
                range.start,
                range.end,
                entry.bytes.len()
            )));
        }
        Ok(&entry.bytes[range])
    }

    /// バイト列を取り込む。内容ハッシュで識別し、同一内容が既存なら
    /// その ID を返し（先のレコードを保持したまま）何も上書きしない。
    ///
    /// `sample_rate`: 不明なら `None`、`Some(0)` は不正。
    /// `channels`: 不明なら 0、それ以外は正数。
    pub fn import_bytes(
        &mut self,
        original_name: impl Into<String>,
        bytes: Vec<u8>,
        sample_rate: Option<u32>,
        channels: u16,
        frame_count: Option<u64>,
    ) -> Result<MediaId> {
        self.import_bytes_with_source(
            None,
            original_name,
            bytes,
            sample_rate,
            channels,
            frame_count,
        )
    }

    /// 取り込み元パス付きでバイト列を取り込む（[`Self::import_bytes`] と同じ規則）。
    pub fn import_bytes_with_source(
        &mut self,
        source_path: Option<String>,
        original_name: impl Into<String>,
        bytes: Vec<u8>,
        sample_rate: Option<u32>,
        channels: u16,
        frame_count: Option<u64>,
    ) -> Result<MediaId> {
        if sample_rate == Some(0) {
            return Err(CoreError::InvalidInput(
                "sample_rate must be positive or None".into(),
            ));
        }
        let id = MediaId::from_digest(sha256(&bytes));
        if self.entries.contains_key(&id) {
            return Ok(id);
        }
        let record = MediaRecord {
            id,
            original_name: original_name.into(),
            source_path,
            sample_rate,
            channels,
            frame_count,
            byte_len: bytes.len() as u64,
        };
        self.entries.insert(id, StoredMedia { record, bytes });
        Ok(id)
    }

    /// プロジェクト復元専用: 宣言された ID（ハッシュ）とバイト列の一致を検証して登録する。
    /// ハッシュ不一致は [`CoreError::HashMismatch`]、同一 ID の重複登録は `DuplicateId`。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn restore_entry(
        &mut self,
        expected: MediaId,
        source_path: Option<String>,
        original_name: impl Into<String>,
        sample_rate: Option<u32>,
        channels: u16,
        frame_count: Option<u64>,
        bytes: Vec<u8>,
    ) -> Result<MediaId> {
        if sample_rate == Some(0) {
            return Err(CoreError::InvalidInput(
                "sample_rate must be positive or None".into(),
            ));
        }
        if self.entries.contains_key(&expected) {
            return Err(CoreError::DuplicateId(format!(
                "media {} duplicated in project",
                expected.to_hex()
            )));
        }
        let actual = MediaId::from_digest(sha256(&bytes));
        if actual != expected {
            return Err(CoreError::HashMismatch {
                media_id: expected,
                expected_hex: expected.to_hex(),
                actual_hex: actual.to_hex(),
            });
        }
        let record = MediaRecord {
            id: expected,
            original_name: original_name.into(),
            source_path,
            sample_rate,
            channels,
            frame_count,
            byte_len: bytes.len() as u64,
        };
        self.entries.insert(expected, StoredMedia { record, bytes });
        Ok(expected)
    }

    /// ファイルを取り込む。原本ファイル自体は変更されない（読み取りのみ）。
    /// 形式メタデータ（サンプルレート等）は不明として登録する。
    pub fn import_file(&mut self, path: &Path) -> Result<MediaId> {
        let bytes = std::fs::read(path).map_err(|source| CoreError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.import_bytes_with_source(
            Some(path.to_string_lossy().into_owned()),
            name,
            bytes,
            None,
            0,
            None,
        )
    }

    /// 対象メディアについてハッシュを再計算し、記録値と照合する。
    /// 一致しなければ [`CoreError::HashMismatch`]。
    pub fn verify(&self, id: MediaId) -> Result<()> {
        let entry = self.entries.get(&id).ok_or(CoreError::MediaNotFound(id))?;
        let actual = MediaId::from_digest(sha256(&entry.bytes));
        if actual != id {
            return Err(CoreError::HashMismatch {
                media_id: id,
                expected_hex: id.to_hex(),
                actual_hex: actual.to_hex(),
            });
        }
        Ok(())
    }

    /// 全メディアを検証する。1 件でも失敗すればそのエラーで打ち切る。
    pub fn verify_all(&self) -> Result<()> {
        for id in self.entries.keys() {
            self.verify(*id)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deduplicates_by_content_and_preserves_first_record() {
        let mut store = MediaStore::new();
        let a = store
            .import_bytes("first.wav", b"hello".to_vec(), Some(48_000), 2, None)
            .unwrap();
        let b = store
            .import_bytes("second.wav", b"hello".to_vec(), Some(44_100), 1, None)
            .unwrap();
        assert_eq!(a, b);
        assert_eq!(store.len(), 1);
        let rec = store.get(a).unwrap();
        assert_eq!(rec.original_name(), "first.wav");
        assert_eq!(rec.sample_rate(), Some(48_000));
        assert_eq!(rec.channels(), 2);
        assert_eq!(rec.byte_len(), 5);
        store.verify(a).unwrap();
    }

    #[test]
    fn different_content_gets_different_ids() {
        let mut store = MediaStore::new();
        let a = store
            .import_bytes("a", b"x".to_vec(), None, 0, None)
            .unwrap();
        let b = store
            .import_bytes("b", b"y".to_vec(), None, 0, None)
            .unwrap();
        assert_ne!(a, b);
        assert_eq!(store.len(), 2);
    }

    #[test]
    fn reads_do_not_mutate_original() {
        let mut store = MediaStore::new();
        let id = store
            .import_bytes("a.wav", b"0123456789".to_vec(), None, 0, None)
            .unwrap();
        assert_eq!(store.read_range(id, 2..5).unwrap(), b"234");
        assert_eq!(store.bytes(id).unwrap(), b"0123456789");
        assert!(
            store
                .read_range(id, std::ops::Range { start: 5, end: 3 })
                .is_err()
        );
        assert!(store.read_range(id, 0..11).is_err());
        store.verify(id).unwrap();
    }

    #[test]
    fn tampering_is_detected() {
        let mut store = MediaStore::new();
        let id = store
            .import_bytes("a.wav", b"original".to_vec(), None, 0, None)
            .unwrap();
        // テスト専用の改ざん（同一モジュール内からのみ可能）。
        store.entries.get_mut(&id).unwrap().bytes[0] = b'X';
        let err = store.verify(id).unwrap_err();
        assert!(matches!(err, CoreError::HashMismatch { .. }), "{err:?}");
        assert!(store.verify_all().is_err());
    }

    #[test]
    fn hex_roundtrip_and_validation() {
        let mut store = MediaStore::new();
        let id = store
            .import_bytes("a", b"data".to_vec(), None, 0, None)
            .unwrap();
        assert_eq!(MediaId::parse_hex(&id.to_hex()).unwrap(), id);
        assert!(MediaId::parse_hex("short").is_err());
        assert!(MediaId::parse_hex(&"zz".repeat(32)).is_err());
    }

    #[test]
    fn import_file_reads_without_modifying() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("kss-media-test-{}.bin", std::process::id()));
        std::fs::write(&path, b"file-bytes").unwrap();
        let mut store = MediaStore::new();
        let id = store.import_file(&path).unwrap();
        assert_eq!(store.bytes(id).unwrap(), b"file-bytes");
        assert_eq!(
            store.get(id).unwrap().original_name(),
            path.file_name().unwrap().to_string_lossy()
        );
        let _ = std::fs::remove_file(&path);
        // 存在しないパスは Io エラー。
        let missing = dir.join("kss-definitely-missing-xyz.bin");
        assert!(matches!(
            store.import_file(&missing),
            Err(CoreError::Io { .. })
        ));
    }

    #[test]
    fn zero_sample_rate_rejected() {
        let mut store = MediaStore::new();
        assert!(
            store
                .import_bytes("a", b"x".to_vec(), Some(0), 1, None)
                .is_err()
        );
        assert!(store.is_empty());
    }
}
