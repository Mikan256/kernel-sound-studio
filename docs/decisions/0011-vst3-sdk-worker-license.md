# ADR-0011: VST3 SDK ワーカー統合とライセンス実測（MIT）

- Status: Accepted
- Date: 2026-12-27

関連: [アーキテクチャ](../architecture.md) / [ADR-0002](0002-compile-time-container-profiles-external-worker.md) / [ADR-0006](0006-licensing.md) / [ADR-0007](0007-audio-engine-sfz-clap.md) / [README](../../README.md)

## Context

T36 では、`crates/kss-plugin-host` のフレーム化バイナリプロトコル
（`CMD_LOAD` / `CMD_PROCESS` / `CMD_SAVE_STATE` / `CMD_LOAD_STATE` /
`CMD_SET_PARAM` / `CMD_SIMULATE_CRASH` / `CMD_SHUTDOWN`）を話す外部 C++ VST3
ワーカーを追加し、`PluginFormat::Vst3` のディスクリプタ `id` を VST3 バンドル／
モジュールのパスとして隔離ロードする必要がありました。ワークスペースは
`unsafe_code = "forbid"` を維持するため、VST3 SDK の C++ ABI はワーカー側へ
隔離します。

ライセンスについては、ADR-0006（2026-12-26）が「VST3 SDK は GPLv3 または
Steinberg ライセンスのデュアル。どちらで配布するかは T3/T6 で確認」と記録して
いました。T36 で VST3 SDK の固定 commit
`3cdf9ca5d1f5b1b21e0a86832aa4abe55607bd96` を取得して確認したところ、
`LICENSE.txt`（トップレベルおよび `base` / `pluginterfaces` / `public.sdk`）は
**MIT License（Copyright (c) 2026 Steinberg Media Technologies GmbH）** であり、
SDK README に「VST 3 SDK is under MIT license」「Licensing under GPLv3 and the
Steinberg proprietary license is no longer available」と明記されていました。
依頼時の前提（GPLv3/Steinberg デュアル）は現行 SDK では古くなっています。

この環境には `sfizz.vst3`（実 `sfizz.vst3` バンドル（検証環境で用意））
があり、VST3 SDK のホスティング API（`Module` / `PlugProvider` /
`IComponent` / `IEditController` / `IAudioProcessor` / `IEventList` /
`IParameterChanges` / `ProcessData`）で実プラグインをロード・発音・状態保存
できることを確認しました。

## Decision

- **ネイティブ VST3 ワーカーをリポジトリに追加する**（`native/vst3-worker/`）。
  `src/kss_vst3_worker.cpp` が既存の framed protocol を実装し、VST3 バンドル／
  モジュールを `Module::create` + `PlugProvider` でロードする。バス／スピーカー
  アレンジメント、`ProcessSetup`、`ProcessData`、`IEventList`（NoteOn/NoteOff）、
  `IParameterChanges`（normalized パラメータ）、状態保存／復元、レイテンシ取得
  （`IAudioProcessor::getLatencySamples`）、`terminate` を最小実装する。
  `CMD_SIMULATE_CRASH` は実際に `abort()` してクラッシュ隔離を検証可能にする。
- **SDK はリポジトリへ同梱せず、ビルド時取得＋固定 commit とする。**
  `native/vst3-worker/build.sh` が `vst3sdk` と必要なサブモジュール
  （`base` / `pluginterfaces` / `public.sdk`）を `.sdk/vst3sdk`（git-ignore）へ
  取得し、固定 commit と一致しない場合は失敗する。`KSS_VST3_SDK_DIR` で既存
  チェックアウトを再利用できる。ビルドは `g++`（C++17）のみで cmake 不要
  （Linux x86-64 で検証）。バイナリは `.gitignore` しコミットしない。
- **ライセンス表示**: 実測した MIT ライセンス本文の写しを
  `native/vst3-worker/THIRD_PARTY_VST3_SDK_LICENSE.txt` と
  `native/vst3-worker/README.md` に置く。以前の GPLv3/Steinberg デュアル前提
  だった経緯と、プロジェクト全体の配布ライセンス決定（MIT の組み合わせ、
  GPLv3 を選ぶ場合の条件、Steinberg 商用ライセンス代替の要否）は
  **Conductor／ユーザー確認事項として残す**。
- **Rust ホスト統合**: `kss-plugin-host` に
  `resolve_vst3_worker_executable()`（`KSS_VST3_WORKER` → 実行ファイル隣接／
  祖先 → カレントの `native/vst3-worker/kss-vst3-worker` → `plugins/`）を追加し、
  `PluginHost` は既存の `kss-plugin-worker`（CLAP／参照モック）と VST3 ワーカーを
  形式別に共存させる。`PluginFormat::Vst3` かつパス形式 `id` の場合は VST3
  ワーカーを使い、パス不在は `PluginUnavailable`、ワーカー不在は
  `KSS_VST3_WORKER` を案内する `WorkerLaunch` を返す。非パス ID の参照モック
  （`mock.vst3.gain` 等）は従来の in-process／モック経路を維持する。
  `PluginDescriptor::vst3_bundle(path, name)` でパスからディスクリプタを作れる。
- **Vst3Policy を既定有効化する**: `Vst3Policy::Enabled` を既定とし、
  `Vst3Policy::Disabled` で明示的に拒否できる。旧称 `EnabledExperimental` は
  後方互換として許可を維持する。`Disabled` の場合は
  `PluginError::UnsupportedFormat` を返す。
- **状態形式**: ワーカーは `"KSSVST3\0"` ヘッダ＋version(1)＋component state＋
  controller state で保存し、生の VST3 component state（`.vststate` や sfizz の
  v6 セッション状態）もロード時に受理する。これにより既存 sfizz 状態との
  相互運用と状態保存→別インスタンス復元を検証できる。
- **テスト方針**: `crates/kss-plugin-host/tests/vst3_integration.rs` は
  `KSS_VST3_WORKER`／`KSS_VST3_PLUGIN` が揃った環境で実 `sfizz.vst3` の
  非無音発音、状態保存／復元、レイテンシ、パラメータ設定、不正状態の
  `State` エラーとインスタンス生存、クラッシュ隔離→自動復旧、ポリシー／
  未検出エラーを検証する。環境依存が無い場合は理由付きでスキップする。
  実 sfizz.vst3 を使ったプロトコル直接実測では peak 0.0996（v6 状態指定）／
  0.2718（既定音）を得た。

## Consequences

- 良い点:
  - `PluginFormat::Vst3` が製品ホスト境界で実際に使えるようになり、実
    `sfizz.vst3` が隔離プロセスで非無音出力・状態復元・クラッシュ復旧できる。
  - SDK 本体をコミットせず固定 commit の取得スクリプトにしたため、リポジトリ
    サイズと再現性の両面を抑えられる（cmake 不要、g++ のみ）。
  - 現行 SDK の MIT ライセンスを実測で確認でき、以前の GPLv3/Steinberg
    デュアル前提を更新できた（ライセンス本文も同梱）。
  - CLAP／参照モック経路と形式別に共存し、既存テスト・安全性を壊さない。
- トレードオフ／制約:
  - プロジェクト全体の配布ライセンスとの整合（Apache-2.0 等を採用する場合の
    MIT 表示義務、GPLv3 採用時の条件、Steinberg 商用ライセンス代替、VST
    商標利用ガイドライン）は未確定であり、配布前の確認が必要。
  - ビルド初回に git/ネットワークが必要（オフライン環境では
    `KSS_VST3_SDK_DIR` で SDK を事前配置する必要がある）。
  - Windows/macOS 用ワーカーのビルド・配布は未整備（Linux x86-64 のみ検証）。
  - VST3 の GUI エディタ（`IPlugView`）、パラメータ列挙 UI、プリセット／
    バイパス、複数出力バス（`sfizz-multi` 等）や全クラス選択は未対応。
  - 検証は `sfizz.vst3` のみ。他社 VST3 プラグインでのバス／スピーカー／
    パラメータ互換は未検証。
  - アプリケーション（DAW/Retro の UI・プロジェクト設定）への接続は
    後続 T37/T38 の範囲で、本タスクではホスト境界までを統合した。

## Alternatives

- **VST3 SDK をリポジトリへ完全同梱する**: 動作は自己完結するが、SDK 取得物が
  大きくライセンス表示・更新管理の負債になるため、固定 commit 取得スクリプト＋
  MIT ライセンス写し同梱を選択した。
- **GPLv3 配布を前提に SDK を組み込む**: 現行 SDK は MIT であり GPLv3 選択の
  必要がないうえ、プロジェクト全体のライセンス決定は Conductor 確認事項の
  ため、製品方針として確定しない。
- **Rust から VST3 ABI を直接 FFI 呼び出し**: `unsafe_code = "forbid"` と
  クラッシュ隔離の原則（ADR-0002）に反するため不採用。
- **`sfizz.vst3` を直接使わず CLAP/VST3 をモックのみで検証**: 実プラグインの
  非無音・状態互換・クラッシュ隔離を確認できないため不採用。
- **`Vst3Policy` を既定無効のままにする**: ユーザー要望「VST3 が使えるように」に
  対して既定で使える経路にならないため不採用。`Disabled` で明示無効化を用意した。

## Open Questions

- プロジェクト全体の配布ライセンス（Apache-2.0 等）と VST3 SDK の MIT、および
  GPLv3 を選ぶ場合の条件・Steinberg 商用ライセンス代替の要否をどう確定するか
  （Conductor／ユーザー確認事項）。
- 固定する VST3 SDK のバージョン更新方針と、CI でオフライン時にどう SDK を
  キャッシュ／配布するか。
- Windows/macOS ワーカーのビルド・配布手順と、他社 VST3 プラグインでの
  互換検証。
- アプリ統合（T37/T38）での VST3 ディスクリプタ生成・プロジェクト保存・
  `crates/kss-app/src/project.rs` の VST3 ブロック解除・エラー表示。


## T38 追記（2026-12-27）

- アプリ UI 統合を完了しました。DAW Inspector のプラグインラックから VST3 バンドル/`.so` パスを読み込み、`PluginDescriptor::vst3_bundle` → `PluginHost` の VST3 ワーカー経路へ接続します。プラグインカード、パラメータ適用（`set_parameter`、例: `"0"`）、状態保存/復旧/最後を削除、参照 CLAP 挿入、SFZ 操作を提供します。
- `project.rs` の v2 永続化は VST3 レコード（`format: "vst3"`、パス ID、latency、状態 Base64）を保存・復元し、破損/パス不在/worker 不在は編集を保持したまま明示エラーにします。実 `sfizz.vst3` の往復・状態復元・非無音（DAW スモーク: live peak 0.0314 / restored peak 0.3289）を確認済みです。
- `scripts/package.sh` は存在すれば `kss-vst3-worker` と MIT ライセンス写し（`licenses/VST3-SDK-MIT.txt`）を同梱します。SDK 本体・プラグイン本体は同梱しません。
- 残課題: `IPlugView` GUI エディタ、パラメータ列挙/プリセット管理 UI、OS ファイル選択ダイアログ、Windows/macOS ワーカー、他社 VST3 バス/スピーカー構成、製品全体の配布ライセンス整合（Open Questions のまま）。
