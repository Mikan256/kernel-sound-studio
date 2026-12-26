# ADR-0010: 配布形態と sfizz 同梱方針（ダウンロード取得・都度ビルド）

- Status: Accepted
- Date: 2026-12-26

関連: [ADR 一覧](README.md) / [配布](../distribution.md) / [ADR-0006](0006-licensing.md) / [ADR-0007](0007-audio-engine-sfz-clap.md) / [ADR-0008](0008-sfz-playback-sfizz-render-worker.md) / [ADR-0009](0009-sfz-clap-worker-and-retro-pattern.md) / [README](../../README.md)

## Context

T22 では Linux（tar.gz、可能なら AppImage）＋ Windows（ZIP）の配布物と GitHub Actions による Release 添付が求められました。あわせて `sfizz_render` / `sfizz.clap` / `native/clap-worker` の同梱・取得方針を決める必要があります。sfizz は BSD-2-Clause で再配布自体は可能ですが、nightly 資産であり固定版・互換保証が無く（ADR-0007 / ADR-0009）、リポジトリへバイナリを直接コミットすると更新・監査が難しくなります。一方で同梱しない場合、利用者は SFZ 再生に必要な外部バイナリを別途用意しなければなりません。

## Decision

- **配布ワークフローを追加する**（`.github/workflows/release.yml`）。タグ push（`v*`）では Linux tar.gz と Windows ZIP をビルドしてワークフロー成果物へアップロードし、GitHub Release へ添付します。`workflow_dispatch` では成果物のみ生成します。既存 CI（`ci.yml`）は壊さず、ヘッドレス Wayland スクリーンショットと性能ベースラインのジョブを追加します。
- **パッケージングは `scripts/package.sh` に一本化する**。Linux（tar.gz、任意で AppImage）／Windows（ZIP）のステージングとアーカイブ生成を行い、`KSS_VERSION`・`--skip-build`・チェックサム（`.sha256`）を扱います。
- **sfizz バイナリはリポジトリにコミットせず、パッケージング時にのみ取得して同梱する**。取得経路は (1) `KSS_SFIZZ_RENDER` / `KSS_SFIZZ_CLAP` による明示パス、(2) `scripts/fetch-sfizz.sh` による上流 nightly 資産のダウンロード（`SFIZZ_DOWNLOAD=1` 時）。同梱する場合は BSD-2-Clause の LICENSE を `licenses/` に必ず入れます。取得できない場合は SKIP を明示して継続し、アプリ側では SFZ 再生時に明示エラー／理由付きスキップになります。
- **`kss-clap-worker` はソースから都度ビルドする**。既存の `native/clap-worker/build.sh`（g++ のみ、cmake 不要）を配布ワークフローでも使い、Linux アーカイブへ同梱します。バイナリ自体は従来どおり `.gitignore` 対象です。Windows ビルドは未整備とし、Windows アーカイブには含めません（残課題として明記）。
- **AppImage は任意成果物とする**。`appimagetool` がある場合のみ生成し、無い場合は SKIP します。tar.gz を正規の Linux 配布物とします。

## Consequences

- 良い点:
  - リポジトリに外部バイナリを持ち込まず、ライセンス表記（BSD-2-Clause / MIT / OFL）と取得元を配布時に一箇所で追跡できます。
  - タグ push だけで Linux / Windows の成果物と Release が揃い、通常 CI の実行時間に影響しません。
  - オフライン環境でも「sfizz 無しでビルド・パッケージング成功」という状態を明示できます。
- トレードオフ / 残課題:
  - nightly 資産依存のため、同梱する sfizz の固定版・状態形式互換は保証されません。Release 時は取得元と日付の記録が必要です。
  - Windows では `sfizz.clap` を自動取得できず（上流は `.exe` インストーラ形式）、`kss-clap-worker` の Windows ビルドも未整備です。Windows の CLAP 経路は現状利用できません。
  - AppImage は任意生成であり、アイコン等の作り込みは未整備です。

## Alternatives

- **sfizz バイナリをリポジトリへ直接コミットして同梱する**: 更新・差し替えのレビューが困難で、nightly の互換性リスクも追跡しづらいため不採用。
- **sfizz を一切同梱せず利用者任せにする**: ライセンス上の懸念は最小ですが、配布物の単体完成度が下がります。取得できた場合のみ同梱する折衷を採用しました。
- **CMake によるワーカー／sfizz のソース一括ビルド**: 既存方針（g++ のみ、cmake 不要、別プロセス隔離）と衝突するため不採用。

## Open Questions

- sfizz の固定版（nightly 以外）での状態形式互換をいつ確定するか。
- Windows 向け `kss-clap-worker` のビルド方法と `.clap` バンドルの取得方法。
- AppImage を正規配布物に昇格させる条件（アイコン、`linuxdeploy` 等の導入）。
