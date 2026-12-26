# ADR-0008: SFZ 再生統合（外部 sfizz_render ワーカー）と Retro ワークフロー

- Status: Accepted
- Date: 2026-12-26

関連: [アーキテクチャ](../architecture.md) / [ADR-0002](0002-compile-time-container-profiles-external-worker.md) / [ADR-0006](0006-licensing.md) / [ADR-0007](0007-audio-engine-sfz-clap.md) / [ロードマップ](../roadmap.md) / [README](../../README.md)

## Context

T13 では、T4/T6 のスパイクとプラグインホスト境界を前提に、実 SFZ 再生経路を製品へ統合する必要があります。ADR-0007 の第一候補は `sfizz.clap` を外部 C++ ホスト／ワーカー経由でロードする経路でしたが、現行ワークスペースには次の制約があります。

- ワークスペースは `unsafe_code = "forbid"` で、CLAP の C ABI を直接呼ぶ Rust コードを持てない。
- 外部 C++ CLAP ホストをビルド・配布する仕組み（C++ ツールチェーン前提のビルド、CLAP 規格ヘッダの同梱、Linux/Windows 両方のワーカーバイナリ配布）をまだ持たない。CLAP ヘッダは MIT だが製品ワークスペースへ未同梱であり、CI で再現可能な形で C++ ホストをビルドできない。
- 確認済みの `sfizz.clap` は nightly ビルドで、CLAP 状態は SFZ パスを含む内部バイナリ形式（v6）であり、固定リリース・形式互換の保証がない。さらに実プラグインのロードはホストと同一プロセスで動くため、ADR-0002 のとおり別プロセス隔離が必須。
- 一方、`sfizz_render` は BSD-2-Clause の単体実行ファイルで、ADR-0007 のスパイクで非無音レンダと異常系（存在しない SFZ はエラー終了）を実測済み。外部プロセスとして呼び出せば、製品ワークスペースへ C/C++ 依存や FFI を持ち込まずに決定的なオフライン SFZ 合成を接続できる。
- 実機での聴取確認（物理出力デバイスからの音出し）と、実 `sfizz.clap` を製品ワーカーでロードする検証は、この環境では実施できない。この制約は隠さない。

## Decision

- **SFZ 再生経路は外部 `sfizz_render` ワーカー（決定論的オフライン合成）を採用する。** `kss-engine::sfz::SfzRenderer` が MIDI イベント列を一時 SMF へ書き出し、`sfizz_render --sfz ... --midi ... --wav ...` を別プロセス実行して PCM 音声を取り込み、`Engine` の再生／オフラインレンダへ接続する。ノート編集後の再生では再レンダする。
- **実行ファイル解決とエラーを明示する。** 探索順は環境変数 `KSS_SFIZZ_RENDER` → `PATH` 上の `sfizz_render`。SFZ 未指定（`SfzNotSpecified`）、SFZ 不在（`SfzNotFound`）、レンダラ不在（`SfzRendererUnavailable`）、実行失敗（`SfzRenderFailed`）を区別してエラーにする。DAW / Retro のノート再生で SFZ が未指定・不在なら再生を開始せず明示エラーを返す。
- **Retro プロファイルの `StubContainer` を実体コンテナ `kss-container-retro` に置き換える。** Retro はピアノロール MIDI 編集（DAW の編集モデル再利用、Undo/Redo）、SFZ 音源、ビット低減 FX（既定 ON: 8 bit / 半サンプルレート）を持ち、`retro-view` をネイティブ GPUI パネルとして表示する。DAW のプラグインラックからも SFZ を設定できる。
- **`sfizz.clap` 経路は将来の差し替え候補として保持する。** 現行の `kss-plugin-host` の CLAP ロードは参照モック境界のみで、実 `sfizz.clap` のロードは製品に統合していない。外部 C++/ワーカーを再現可能にビルド・配布できるようになった時点で、同じワーカー境界へアダプタを追加する。
- **検証方針**: `cargo test --workspace` では `sfizz_render` が無い環境で実 SFZ テストを理由付きスキップする。`KSS_SFIZZ_RENDER` または `PATH` に実 `sfizz_render` がある環境では非無音レンダ・PCM16 決定性を検証する。`kss-app --smoke --profile retro` は実 SFZ が無い場合もスキップ理由を表示して他の Retro 手順を検証する。実機聴取は手動／`#[ignore]` のデバイス依存確認に分離する。

## Consequences

- 良い点:
  - 外部クレート・C/C++ ビルド・`unsafe` を追加せず、SFZ の実音声をエンジン／DAW／Retro の再生経路へ接続できる。
  - SFZ 未指定・不在・レンダラ不在・実行失敗の切り分けが明確で、UI とテストの双方で同じエラーを表示できる。
  - `sfizz_render` は外部 Worker なので、クラッシュや異常終了がホストプロセスを巻き込まない。
  - Retro プロファイルがプレースホルダから実ワークフロー（MIDI 編集＋SFZ＋ビット低減）へ移行する。
- トレードオフ:
  - `sfizz_render` は製品に同梱せず、実行環境に別途必要（無ければ SFZ 再生は明示エラー、スモーク／テストはスキップ）。配布時は sfizz の BSD-2-Clause 表示・同梱方針を別途整備する必要がある。
  - オフライン合成のため、SFZ パラメータのリアルタイム変調や MIDI 演奏中の即時再レンダはできない。ノート編集や SFZ 変更ごとに再レンダが走る。
  - 実 `sfizz.clap` のプラグイン隔離ロード／状態保存は未統合であり、実プラグイン検証の制約が残る。
  - macOS / Windows 実機、実出力デバイスからの聴取は未検証（Windows は `sfizz_render.exe` の存在確認のみ）。

## Alternatives

- **`sfizz.clap` を外部 C++ ワーカーで今すぐ統合する**: ADR-0007 の第一候補だが、CLAP ヘッダ同梱・C++ ホストのビルド／配布・nightly 状態形式追従が必要で、現行の純 Rust ワークスペースと CI では再現不能。将来の差し替え候補として保留。
- **`libsfizz` を直接 FFI で呼ぶ**: `unsafe_code = "forbid"`、CMake/C++ ビルド、Linux の開発パッケージ不在のため不採用（ADR-0007 と同じ）。
- **純 Rust の簡易シンセだけで SFZ を代替する**: SFZ のサンプル／リージョン／ベロシティを再現せず「実 SFZ 再生」にならないため不採用。既存の簡易シンセは SFZ 未設定時の非ノート経路・参照用に残す。
- **アプリ内で sfizz を同一プロセス実行する**: 外部プロセス隔離の原則（ADR-0002）に反し、異常終了時に UI を巻き込むため不採用。

## Open Questions

- 固定版 `sfizz_render` / `sfizz.clap` のバージョン固定、ライセンス表示・同梱手順（Linux/Windows）。
- 実 `sfizz.clap` を外部 C++ ワーカーとして隔離ロードするためのビルド・配布パイプラインと、状態形式（v6 系）の互換性追従。
- 実機出力デバイスでの聴取確認と、Windows 実機での `sfizz_render.exe` / CLAP 動作検証。
