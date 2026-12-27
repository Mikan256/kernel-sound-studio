# ADR-0006: ライセンス方針（依存・フォント・プラグイン SDK・外部エングレーバ）

## Status

Accepted

## Date

2026-12-26

関連: [ADR 一覧](README.md) / [アーキテクチャ](../architecture.md) / [ADR-0003](0003-gpui-stack-wayland-no-webview.md) / [ADR-0004](0004-score-engraving-from-scratch.md) / [README](../../README.md) / [企画書（code_artifact.md）](../../code_artifact.md)

## Context

本プロジェクトは OSS として公開し、Linux（Wayland）/ Windows 向けに単一 GPUI アプリを配布します。依存する UI クレート、音楽フォント（Bravura）、プラグイン SDK（VST3/CLAP）、サウンドフォント再生（sfizz）などは、それぞれライセンス条件が異なります。特に、Zed 本体の `ui` / `workspace` クレートは GPL であり、GPUI 本体（Apache-2.0）と同じ感覚で流用できるわけではありません。また VST3 SDK はデュアルライセンスであり、OSS 配布との両立は製品方針として確認が必要です。

外部エングレーバ（Verovio / LilyPond / MuseScore 等）は、テストや基準データ生成には有用ですが、製品動作への組込みはライセンス確認なしには行いません。

## Decision

- **gpui=0.3.0 と gpui-component=1.1.0 は Apache-2.0** として採用します（[ADR-0003](0003-gpui-stack-wayland-no-webview.md)）。両クレートのライセンス表記を含め、Apache-2.0 の条件を満たします。
- **Zed 本体の `ui` / `workspace` クレートは GPL のため流用しません。** Zed 本体由来のコードやクレートを、本プロジェクトへコピー・依存しません。必要な UI 部品は `gpui-component` の範囲でまかないます。
- **Bravura は OFL（SIL Open Font License 1.1）** として使用します（[ADR-0004](0004-score-engraving-from-scratch.md)）。フォントの再配布条件に従い、ライセンス文を含めます。
- **UI 書体（Instrument Sans / IBM Plex Sans JP / JetBrains Mono）も SIL OFL 1.1** として同梱・使用します（T29、[design-system](../design-system.md) §4）。各書体の OFL 本文を `assets/fonts/OFL-*.txt` に同梱し、配布アーカイブの `licenses/` へ含めます。
- **VST3 SDK は GPLv3 または Steinberg ライセンスのデュアル** です。どちらで配布するかは製品方針として **T3/T6 で確認** します。確認が済むまでは、VST3 SDK を製品に同梱する前提で設計・配布せず、ホスト実装（T6）の着手順序とライセンス条件を切り分けて扱います。
  - **2026-12-27 追記（T36 実測）**: 固定 commit `3cdf9ca5…` の VST3 SDK `LICENSE.txt` は **MIT License**（Copyright (c) 2026 Steinberg Media Technologies GmbH）で、README に GPLv3／Steinberg proprietary license は利用不可、MIT へ移行した旨の記載を確認しました。経緯と採用判断は [ADR-0011](0011-vst3-sdk-worker-license.md) を参照。SDK はリポジトリへ同梱せず、ビルド時取得（固定 commit）とし、MIT ライセンス写しを `native/vst3-worker/THIRD_PARTY_VST3_SDK_LICENSE.txt` に同梱します。プロジェクト全体の配布ライセンスとの整合（および GPLv3 を選ぶ場合の条件・Steinberg 商用ライセンス代替の要否）は引き続き Conductor／ユーザー確認事項です。
- **sfizz・CLAP・Verovio/LilyPond/MuseScore 等のライセンスは、採用／スパイク前に確認します。** 特に sfizz と CLAP は T4 の SFZ/CLAP スパイクの前に、Verovio / LilyPond / MuseScore 等の外部エングレーバはテスト利用の範囲と条件を、採用判断の前に確認します。**外部エングレーバはテスト用のみ** とし、製品動作への組込みは行いません（基準データ生成・MuseScore 往復検証のみ）。
- **依存ライセンス一覧を整備する方針** とします。採用する依存・フォント・SDK・外部ツールについて、名称・ライセンス・配布形態（同梱／リンク／テストのみ）を一覧化し、配布前に最新状態へ追従させます。

## Consequences

- 良い点:
  - Apache-2.0（gpui / gpui-component）と OFL（Bravura）は OSS 配布と両立しやすく、条件が明確です。
  - GPL な Zed 本体クレートを流用しないことで、本体ライセンスへの汚染を避けられます。
  - VST3 SDK のデュアル条件を T3/T6 で確認するまで製品同梱を前提にしないため、後戻りのリスクを抑えられます。
  - sfizz / CLAP / 外部エングレーバを「採用・スパイク前に確認」対象とし、ライセンス一覧で追跡できます。
- トレードオフ:
  - 依存を追加するたびにライセンス一覧への登録と確認工数がかかります。
  - VST3 SDK の製品方針が確定するまで、T6 のプラグインホストの配布形態を最終決定できません。
  - 外部エングレーバを製品経路にできないため、記譜品質は自前実装（純 Rust ヘッドレス）で担う必要があります。

## Alternatives

- Zed 本体の `ui` / `workspace` クレートを流用する: GPL であり OSS 配布方針と両立しないため不採用。
- VST3 SDK を確認なしに同梱する: GPLv3 または Steinberg ライセンスのデュアル条件を満たせないおそれがあるため不採用。T3/T6 で確認します。
- 外部エングレーバ（Verovio / LilyPond / MuseScore 等）を製品動作に組み込む: ライセンス確認と同梱条件が重く、ADR-0004 の方針（テスト用のみ）と両立しないため不採用。
- ライセンス一覧を整備せず都度確認する: 依存増大時に見落としが生じるため不採用。

## Open Questions

- VST3 SDK を GPLv3 と Steinberg ライセンスのどちらで扱うか（製品配布形態を含む）は **T3/T6 で確認** します。（2026-12-27 追記: T36 実測で現行 SDK は MIT License と判明。プロジェクト全体の配布ライセンスとの整合、GPLv3 を選ぶ場合の条件、Steinberg 商用ライセンス代替の要否は [ADR-0011](0011-vst3-sdk-worker-license.md) の Open Questions として引き続き要確認。）
- sfizz と CLAP の正確なライセンス条件と配布形態は、T4 の SFZ/CLAP スパイク前に本 ADR の方針に基づき確認します。（2026-12-26 追記: T4 スパイクで sfizz 本体・sfizz-ui は BSD-2-Clause、CLAP は MIT を確認。詳細は [ADR-0007](0007-audio-engine-sfz-clap.md)「スパイク詳細」を参照。）
- Verovio / LilyPond / MuseScore 等をテストに利用する場合の条件（配布物への混入の有無、CI での扱い）は、利用するタスクの前に確認します。
- 依存ライセンス一覧の置き場所・形式・更新タイミングは、最初の配布準備までに確定します。


## T38 追記（2026-12-27）

- VST3 アプリ UI 統合（T38）に伴い、Linux 配布アーカイブでは存在すれば自前ビルドの `kss-vst3-worker` と VST3 SDK MIT ライセンス写し（`licenses/VST3-SDK-MIT.txt`）を同梱します（`scripts/package.sh`）。SDK ソース本体・VST3 プラグイン本体（`sfizz.vst3` 等）はリポジトリにもアーカイブにも同梱しません。VST3 SDK の MIT ライセンス確認は ADR-0011 を参照。製品全体の配布ライセンスとの最終整合は引き続きオープンクエスチョンです。

## T43 追記（2026-12-27）

- Linux 配布物（tar.gz / AppImage）では `kss-vst3-worker`・`kss-clap-worker`・同梱した場合の sfizz（BSD-2-Clause）・フォント OFL 各ライセンス写し（VST3 SDK MIT、CLAP MIT、sfizz BSD-2-Clause、Bravura/UI フォント OFL 3 本）を `licenses/` に含めることを実生成物で確認しました。Windows ZIP でも事前ビルドした `kss-clap-worker.exe` / `kss-vst3-worker.exe` が存在すれば MIT ライセンス写しとともに同梱するよう `scripts/package.sh` を更新しました（CI 検証前提、ローカル Windows 未実行）。対象プラットフォームは Linux / Windows で macOS は対象外、VST3 プラグイン本体（`sfizz.vst3` 等）は引き続き非同梱です。実生成・確認の詳細は [docs/distribution.md](../../docs/distribution.md) を参照。
