//! Bravura (SIL OFL 1.1) フォントの同梱と GPUI テキストシステムへの登録。
//!
//! - 本体: `assets/fonts/Bravura.otf`（Bravura 1.392、Steinberg 提供）を
//!   `include_bytes!` で埋め込み、実行時にファイル配置へ依存しない。
//! - ライセンス本文: `assets/fonts/OFL.txt` を同梱する。
//! - 出典・ハッシュは `docs/score-subset.md` §10 に記録する。
//! - 登録失敗やフォント不在でも panic しない。呼び出し側は戻り値で
//!   実グリフ描画と矩形フォールバックを切り替える。

use std::borrow::Cow;
use std::cell::Cell;
use std::sync::Arc;

use gpui::{App, TextSystem};
use kss_score_layout::BRAVURA_FONT_NAME;

/// Bravura 1.392 の OTF 本体（SIL OFL 1.1）。
pub const BRAVURA_FONT_BYTES: &[u8] = include_bytes!("../../../assets/fonts/Bravura.otf");

/// SIL Open Font License 1.1 の本文（Bravura 同梱分）。
pub const BRAVURA_OFL_TEXT: &str = include_str!("../../../assets/fonts/OFL.txt");

/// `Bravura.otf` の SHA-256（出典記録と改変検知用。`docs/score-subset.md` §10）。
pub const BRAVURA_FONT_SHA256: &str =
    "dca2d90c88437a701b1c2e71fa54e76f9fa41d7deee935d74dc871ea66ecfdd2";

/// `OFL.txt` の SHA-256（同上）。
pub const BRAVURA_OFL_SHA256: &str =
    "c24929be7028026a65ee8894da1e3c36d2a4ccce0548d9ba8ba64509f46319ee";

thread_local! {
    /// `(TextSystem のアドレス, 登録済みか)` のキャッシュ。
    /// `all_font_names()` は列挙コストがあるため、描画フレームごとに
    /// 呼ばないよう結果を覚える。別アプリ（別 TextSystem）では再判定する。
    static REGISTRATION_CACHE: Cell<Option<(usize, bool)>> = const { Cell::new(None) };
}

fn text_system_key(cx: &App) -> usize {
    Arc::as_ptr(cx.text_system()) as usize
}

fn cache_get(key: usize) -> Option<bool> {
    REGISTRATION_CACHE.with(|cache| match cache.get() {
        Some((cached_key, registered)) if cached_key == key => Some(registered),
        _ => None,
    })
}

fn cache_put(key: usize, registered: bool) {
    REGISTRATION_CACHE.with(|cache| cache.set(Some((key, registered))));
}

/// テキストシステムに `Bravura` ファミリーが登録済みかを返す（登録は行わない）。
pub fn bravura_font_registered(cx: &App) -> bool {
    let key = text_system_key(cx);
    if let Some(registered) = cache_get(key) {
        return registered;
    }
    let registered = font_registered(cx.text_system());
    cache_put(key, registered);
    registered
}

fn font_registered(text_system: &TextSystem) -> bool {
    text_system
        .all_font_names()
        .iter()
        .any(|name| name == BRAVURA_FONT_NAME)
}

/// Bravura フォントを GPUI テキストシステムへ登録する。
///
/// 既に登録済み（システムフォント含む）場合は何もせず `Ok(true)`。
/// `add_fonts` が失敗した場合は `Err` を返し、panic はしない。
/// 登録後に名前で確認し、見つからなければ `Ok(false)`。
pub fn register_bravura_font(cx: &mut App) -> Result<bool, String> {
    let key = text_system_key(cx);
    if font_registered(cx.text_system()) {
        cache_put(key, true);
        return Ok(true);
    }
    cx.text_system()
        .add_fonts(vec![Cow::Borrowed(BRAVURA_FONT_BYTES)])
        .map_err(|e| e.to_string())?;
    let registered = font_registered(cx.text_system());
    cache_put(key, registered);
    Ok(registered)
}

/// フォント未登録なら登録を試み、最終的に登録済みかを返す。
///
/// Canvas から毎フレーム呼んでもよい（登録済みならキャッシュで即返る）。
/// 失敗しても panic せず `false` を返し、矩形フォールバックへ委ねる。
pub fn ensure_bravura_font(cx: &mut App) -> bool {
    if bravura_font_registered(cx) {
        return true;
    }
    register_bravura_font(cx).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_font_bytes_look_like_otf() {
        // OpenType/CFF フォントは "OTTO" マジックで始まる。
        assert!(BRAVURA_FONT_BYTES.len() > 100_000);
        assert_eq!(&BRAVURA_FONT_BYTES[..4], b"OTTO");
        assert_eq!(BRAVURA_FONT_BYTES.len(), 512_924);
    }

    #[test]
    fn ofl_text_is_bundled() {
        assert!(BRAVURA_OFL_TEXT.contains("SIL OPEN FONT LICENSE"));
        assert!(BRAVURA_OFL_TEXT.contains("Version 1.1"));
        assert!(BRAVURA_OFL_TEXT.contains("Steinberg"));
        assert!(BRAVURA_OFL_TEXT.contains("Reserved Font Name"));
    }

    #[test]
    fn font_identity_matches_layout_metrics() {
        // レイアウト計測表（kss-score-layout）が前提とするファミリー名と一致させる。
        assert_eq!(BRAVURA_FONT_NAME, "Bravura");
        assert_eq!(BRAVURA_FONT_SHA256.len(), 64);
        assert_eq!(BRAVURA_OFL_SHA256.len(), 64);
    }
}
