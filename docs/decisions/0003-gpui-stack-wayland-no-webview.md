# ADR-0003: GPUI スタック（gpui=0.3.0＋gpui-component=1.1.0）、Wayland 必須、WebView 不採用

- Status: Accepted
- Date: 2026-12-26

関連: [アーキテクチャ](../architecture.md) / [ADR-0001](0001-thin-rust-core-single-gpui-app.md) / [ADR-0002](0002-compile-time-container-profiles-external-worker.md) / [ADR-0006](0006-licensing.md) / [README](../../README.md)

## Context

単一 GPUI アプリ（ADR-0001）の中核として UI フレームワークとコンポーネント集を選ぶ必要があります。企画書では拡張 UI の一方式として Web / Canvas 埋め込みも挙げていましたが、WebView を採ると、Linux のディスプレイサーバ（Wayland / X11）との整合、埋め込みの安定性、テーマ統一、セキュリティ境界のすべてにコストがかかります。

GPUI 0.3.0 の Linux は Wayland が first-class で X11 feature も存在します。そのため「Wayland 必須」を、Wayland を必須の受け入れ・検証環境とする方針として定めます。

またプロジェクトは OSS として公開するため、依存クレートのライセンスが許容範囲（Apache-2.0 等）にあることが前提になります。

## Decision

- UI スタックは `gpui = "0.3.0"`＋`gpui-component = "1.1.0"` を採用します。両者とも **Apache-2.0** ライセンスです。
- 対象プラットフォームは **Linux / Windows** とし、Linux では **Wayland を必須の受け入れ・検証環境** とします。X11 は feature 対応可ですが、必須検証対象は Wayland です。`WAYLAND_DISPLAY` 設定時に接続不可でも自動で X11 フォールバックしない挙動は T2 で確認して方針を定めます。
- **WebView 不採用** とします。UI は GPUI ネイティブ描画で完結します。宣言的 UI スキーマは将来の拡張候補として保留します。
- プロジェクトは **OSS** として公開します。

## Consequences

- 良い点:
  - 描画・入力・テーマが GPUI に統一され、Wayland 環境でも一貫した操作感が期待できます。
  - WebView ランタイムへの依存がなく、配布とセキュリティの表面積を抑えられます。
  - 依存は Apache-2.0 で、OSS 公開と整合します。
- トレードオフ:
  - 必須検証対象は Wayland であり、X11 feature 対応可でも X11 のみの環境の動作保証はしません。`WAYLAND_DISPLAY` 設定時に接続不可でも自動で X11 フォールバックしない挙動は T2 で確認して方針を定めます。
  - バージョン固定（gpui=0.3.0、gpui-component=1.1.0）のため、追随時は明示的なアップグレード作業が必要です。
  - Web 技術で作られた既存ビューの流用はできません。譜面・波形などの複雑ビューは GPUI 描画（譜面レイアウトは純 Rust ヘッドレス、ADR-0004）で担います。

## Alternatives

- WebView 埋め込み（Tauri / wry 等）: 企画書の候補だが、Wayland 必須方針・テーマ統一・配布サイズの観点から不採用。
- X11 を主要対象に加えるのは見送り（Wayland 必須）: 対象を広げられるが、GPUI 0.3.0 で Wayland が first-class であることと優先順位を踏まえ、X11 は feature 対応可とし主要対象には加えません。
- 別 UI フレームワーク（egui / Slint 等）: GPUI 採用の決定（ADR-0001）と一貫させるため不採用。バージョン固定は将来の ADR で見直し可能です。

## Open Questions

- gpui / gpui-component のアップグレード方針と、追随時の回帰確認範囲は T2 以降で確定します。
- Windows での描画・フォント設定の検証項目は T2 で確定します。
- `WAYLAND_DISPLAY` 設定時に接続不可でも自動で X11 フォールバックしない挙動は T2 で確認し、X11 フォールバックの方針を定めます。Wayland を必須検証対象とする方針自体の緩和は、必要性が顕在化した時点で別 ADR とします。

## T2 スパイク結果（2026-12-26 追記）

- 固定バージョン: `gpui = "=0.3.0"`、`gpui-component = "=1.1.0"`、`gpui_platform = "=0.3.0"`（`Cargo.lock` に固定）。
  Linux では `gpui_platform::linux(WindowingModes::WAYLAND)` を使い、feature は `font-kit, wayland, runtime_shaders` のみ有効化（`x11` なし）。
- ワークスペース: `crates/kss-core`（GPUI 非依存の薄いコア骨格）と `crates/kss-app`（バイナリ `kernel-sound-studio`）。CI は `.github/workflows/ci.yml`（ubuntu / windows 両方で fmt・clippy・test・build、Linux では wayland feature 有効化の検証つき）。
- ビルド検証（Linux）: `cargo fmt --check` / `cargo clippy -- -D warnings` / `cargo test`（1 件通過）/ `cargo build` すべて成功。
  - システムの rustc 1.85.1 では、推移依存の最新版が rustc 1.86〜1.95 を要求し解決できなかったため、検証は rustup の stable（1.101.0）で行った。実質の最低 Edition は今後確定する。
  - Linux のネイティブ依存として fontconfig / wayland / xkbcommon の開発ファイルが必要（CI の apt 手順に明記）。手元環境では `RUST_FONTCONFIG_DLOPEN=1` と `libxkbcommon.so` へのシンボリックリンクで回避してビルドした。
- ツールチェーンと実行手順: `rust-toolchain.toml` で 1.101.0（rustfmt / clippy 付き）に固定し、CI も同バージョンを明示する。ビルド要件と実行例は [README の「ビルド要件／開発環境」](../../README.md#ビルド要件開発環境) を参照。
- Wayland 実機起動（確認済み）: 実 Wayland セッション（fcitx5 常駐環境）で起動し、ウィンドウ表示まで到達した（アプリ内計測でプロセス起動から `window opened` まで約 1.41 秒、`compositor=Wayland`、`scale_factor=1.0`、アイドル時 RSS 223,484 kB ≒ 218 MiB、いずれもデバッグビルド）。
- フォールバック挙動:
  - `WAYLAND_DISPLAY` 未設定: アプリ側の事前チェックで理由を表示して終了コード 2 とする（X11 フォールバックなし）。なお事前チェックが無い場合、`gpui_platform_linux` は許可モードに Wayland のみを指定していると不可視の headless 起動になる（ソース確認）。
  - `WAYLAND_DISPLAY` が不正な値（存在しないソケット）の場合: `gpui_platform_linux-0.3.0` 内で panic する（connect 失敗を graceful に扱えない）ことを確認した。今後の課題とする。
- 分数スケーリング: 今回は `scale_factor=1.0` の環境でのみ確認した。分数スケーリング時の表示・描画の検証は未実施（下記の手動未検証項目）。
- DockArea / カスタム Canvas / 日本語 IME: `DockSkin::dock_area` + `panel_handle` で自作パネル（BasePanel + Presentation Panel）を中央タブに配置し、パネル内で GPUI `canvas` + `PathBuilder` による波形描画、および `gpui-component` の `InputState`（IME 入力ハンドラ経由）による入力欄と `InputEvent::Change` ログ出力を実装し、コンパイルと起動を確認した。
- 手動未検証項目（要再確認）:
  - スクリーンショット手段（grim / spectacle 等）が無い環境のため、描画結果の視覚確認（Canvas 波形・Dock のタブバー・日本語フォント表示）は未実施。
  - キー注入手段が無いため、日本語 IME の候補表示・変換・確定の実機確認は未実施（fcitx5 自体は常駐していた）。
  - Dock のドラッグ / 分割 / ズーム等のインタラクション、分数スケーリング環境での表示は未検証。
  - Windows での起動・描画・フォントは未検証。CI（windows-latest）でのビルド成否でまず確認し、実機確認は別途行う。
