# ADR-0009: 実 SFZ CLAP ワーカー統合と Retro ステップパターン

- Status: Accepted
- Date: 2026-12-26

関連: [アーキテクチャ](../architecture.md) / [ADR-0002](0002-compile-time-container-profiles-external-worker.md) / [ADR-0006](0006-licensing.md) / [ADR-0007](0007-audio-engine-sfz-clap.md) / [ADR-0008](0008-sfz-playback-sfizz-render-worker.md) / [README](../../README.md)

## Context

ADR-0008 で外部 `sfizz_render` によるオフライン SFZ 合成を採用しましたが、
実 `sfizz.clap` の製品統合は未達でした。T19 では以下を最小縦切りで到達させます。

- 実 `sfizz.clap` を別プロセスとしてロード・隔離実行する経路（状態保存/復元、
  クラッシュ隔離、レイテンシ報告）。
- T18 ライブ試聴経路から SFZ 音源へ到達する縦切り。
- Retro へのステップ/パターン入力（16 ステップグリッド）とライブ試聴。

制約は ADR-0008 と同じく、Rust ワークスペースの `unsafe_code = "forbid"`、
および外部 C++ ビルドを再現可能にしなければならない点です。検証環境には
`g++`（Debian 14）があり、cmake は未導入でした。

## Decision

- **小型外部 C++ CLAP ワーカーをリポジトリに追加する**
  （`native/clap-worker/`）。スパイク（`/tmp/opencode/kss-sfizz/clap_host.cpp`）を
  一般化し、イベントファイル入力・サンプルレート引数・状態ファイル入出力・
  レイテンシ報告（CLAP latency 拡張）を持つ単発オフライン描画ワーカーとした。
  ビルドは `native/clap-worker/build.sh`（`g++ -std=c++17`、cmake 不要）で再現可能。
  CLAP ヘッダは MIT License で `vendor/clap/` に同梱し、ライセンス表示を同梱する。
- **Rust 側は `kss-engine::sfz::SfzClapRenderer` が事情を担う。**
  ワーカーをレンダごとに子プロセス起動するため、プラグインの abort/segfault は
  明示エラー（`SfzRenderFailed`）として戻り、ホスト（GUI/エンジン）は巻き込まれない。
  保存状態バイト列を返し、次回レンダで `state_in` として復元できる。
  レイテンシは `SfzBackend::Clap { latency_samples }` と `Engine::sfz_latency_samples()`
  で報告する（PDC 用）。
- **バックエンド選択は CLAP 優先、`sfizz_render` フォールバック。**
  `render_sfz_offline_ex` が CLAP 解決（`KSS_SFIZZ_CLAP` + `KSS_CLAP_WORKER`、
  または実行ファイル隣/`plugins/`/カレント配置）できた場合のみ CLAP を試行し、
  失敗時（および未導入時）は `sfizz_render`（`KSS_SFIZZ_RENDER` → `PATH`）へ
  フォールバックする。環境変数で明示指定したパスが不正な場合はフォールバックせず
  明示エラーにする。どちらも無い場合は両方の環境変数名を含む明示エラー。
  `Engine::from_document_with_sfz` / `from_midi_events_with_sfz` は統一経路を使い、
  バックエンド・レイテンシ・保存状態を保持する。従来の `SfzRenderer`
  （`sfizz_render`）は CLI 互換のため残す。
- **Retro に 16 ステップパターンを追加する。**
  `kss-container-retro::pattern::StepPattern`（ON/OFF・ノート・ベロシティ、
  スナップショット Undo/Redo、BPM、ループ MIDI 変換、ライブスケジュール変換）。
  Retro パネルに 16 ステップグリッドと選択ステップ編集ボタン、コマンド
  `retro.pattern_toggle.<index>` / `retro.pattern_clear|undo|redo` /
  `retro.pattern_note_up|down` / `retro.pattern_velocity_up|down` /
  `retro.pattern_preview` を追加した。試聴は SFZ オフライン描画（CLAP 優先）で
  音を確認し、ライブキューへは簡易シンセ発音として投入する。
  パターンは `retro_settings.pattern` としてプロジェクト v2 に保存する
  （欠落時は既定パターンで互換読込。ピアノロール/SFZ 設定/ビット低減は不変）。

## Consequences

- 良い点:
  - 実 `sfizz.clap` が製品の DAW/Retro/エンジン再生経路から鳴る（オフライン描画として）。
  - ワーカーは別プロセス単発起動のため、プラグインクラッシュがホストを巻き込まない。
  - `sfizz.clap` 未導入環境でも従来どおり `sfizz_render` で再生でき、エラー表示が明確。
  - C++ ビルドは g++ のみで再現可能（cmake 不要）。CLAP ヘッダは MIT で表示済み。
- トレードオフ / 残課題:
  - ワーカーは単発オフライン描画であり、長寿命 RPC ワーカーではない。
    SFZ の完全リアルタイム発音（鍵盤演奏の即時発音）は未達で、ライブ試聴キューへの
    パターン投入は簡易シンセ発音、SFZ 音そのものはオフライン試聴で確認する。
  - sfizz CLAP 状態形式は v6 系（nightly/UI ビルド実測）を前提とする。
    固定版 sfizz での互換性は未検証。状態形式が変わる場合はワーカーの
    `default_state` 生成の追従が必要。
  - `sfizz.clap` と `sfizz_render` は製品に同梱しない（利用側が sfizz 配布物から取得）。
    配布時の BSD-2-Clause 表示・同梱方針は別途整備が必要。
  - Windows/macOS 向けワーカーのビルド・配布は未整備（Linux x86-64 のみ検証）。
  - 実出力デバイスでの聴取確認は未実施（Null 出力＋オフライン波形検証まで）。

## Verification

検証環境変数（抜粋）: `KSS_SFIZZ_RENDER=.../sfizz_render`、
`KSS_SFIZZ_CLAP=.../sfizz.clap`、`KSS_CLAP_WORKER=native/clap-worker/kss-clap-worker`。

- `native/clap-worker/build.sh` でビルドし、スパイク楽器で非無音レンダを確認
  （peak 0.0996 / rms 0.0455、state_save 132 bytes、latency_samples=0）。
- `cargo test --workspace`: CLAP 依存テスト（`sfz_clap_integration`）が
  非無音レンダ・状態往復・統一経路の CLAP 選択・不正 SFZ 時のホスト生存を検証。
  依存が無い環境では理由付きスキップ。
- `cargo run -q -p kss-app -- --smoke --profile retro`:
  パターン編集/Undo/Redo、パターン試聴、v2 永続化往復（パターン含む）まで確認。

## Alternatives

- **長寿命 RPC C++ ワーカー**: リアルタイム発音には本命だが、フレーミング・
  ブロック処理・状態同期の設計と検証が大きく、最小縦切りとしては単発描画を優先した。
  将来の差し替え候補として残す。
- **`libsfizz` 直接 FFI**: `unsafe_code = "forbid"` と C++ ビルド依存のため不採用（ADR-0007/0008 と同じ）。
- **CLAP ヘッダをダウンロード前提にする**: CI 再現性が落ちるため、MIT ヘッダを同梱した。
