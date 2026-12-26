# ADR-0001: 薄い Rust コア＋単一 GPUI アプリ

- Status: Accepted
- Date: 2026-12-26

関連: [アーキテクチャ](../architecture.md) / [ADR-0002](0002-compile-time-container-profiles-external-worker.md) / [ADR-0003](0003-gpui-stack-wayland-no-webview.md) / [ADR-0005](0005-non-destructive-media-time-tempo-command-undo.md) / [企画書（code_artifact.md）](../../code_artifact.md)

## Context

企画書（`code_artifact.md`）は「最小の核に自由な外づけを」をコンセプトとし、本体はデータと時間の真実のみを保持するマイクロカーネル設計を求めています。一方で、拡張方式を複数併置すると、UI の描画主導権・状態同期・バージョン管理が複雑化します。

初期段階で必要なのは、(1) コア責務を最小に絞ること、(2) UI を単一の技術スタックで統一し学習コストと描画のばらつきを抑えること、(3) 譜面レイアウトのような純粋な計算を GPUI から分離してテスト可能にすること、です。

## Decision

- **薄い Rust コア** と **単一 GPUI アプリ** の二層構成を採用します。
- コアに残す責務は 4 点に限定します。
  1. 非破壊メディアストア
  2. 時間/テンポモデル
  3. 統一ドキュメントモデル（コマンド Undo の真実）
  4. 実行オーケストレータ（リアルタイム実行と非同期ジョブの窓口）
- アプリ本体は単一の GPUI アプリとし、拡張はその内部のコンパイル時組込コンテナに収めます（詳細は [ADR-0002](0002-compile-time-container-profiles-external-worker.md)）。
- 譜面レイアウトなど計算中心の処理は純 Rust ヘッドレス層に置き、GPUI から分離します（詳細は [ADR-0004](0004-score-engraving-from-scratch.md)）。

## Consequences

- 良い点:
  - コアが小さいため、モデル・時間変換・Undo を単体でテストしやすくなります。
  - UI が単一スタック（`gpui = "0.3.0"`＋`gpui-component = "1.1.0"`）に統一され、テーマ・操作感の一貫性を保ちやすくなります（[ADR-0003](0003-gpui-stack-wayland-no-webview.md)）。
  - 重い処理を外部 Worker へ逃がす境界が明確になります（[ADR-0002](0002-compile-time-container-profiles-external-worker.md)）。
- トレードオフ:
  - 実行時 UI プラグインのような動的拡張は当面できません（保留。ADR-0002 参照）。
  - GPUI のバージョン固定に伴う追随作業が単一アプリに集中します。

## Alternatives

- 複数の UI 技術を併置する（GPUI＋WebView など）: 描画主導権と同期が複雑になり、Wayland 必須環境との整合も取りづらいため不採用（ADR-0003 参照）。
- コアに編集・DSP・推論まで持たせる肥大化した本体: 「薄いコア」のコンセプトに反し、テストと境界の明確化が困難なため不採用。
- アプリを機能ごとに分割して複数プロセスにする: 起動・同期コストが増え、初期版の単一ドキュメント編集には過剰なため不採用。

## Open Questions

- コアと GPUI シェルの具体的なクレート分割（命名・公開 API）は T2（Rust ワークスペース雛形）で骨格を置き、T5（kss-app シェル＋kss-ui トークン/プリミティブ）で確定します。
- 宣言的 UI スキーマは将来の拡張候補として保留します（[ADR-0003](0003-gpui-stack-wayland-no-webview.md)）。現時点では UI は GPUI ネイティブ描画で完結します。
- リアルタイム音声グラフの実行境界（共通エンジン内か、専用スレッドか）の詳細は T4（共通エンジン）で確定します。時間・テンポの基盤は T3（kss-core）で確定します。
