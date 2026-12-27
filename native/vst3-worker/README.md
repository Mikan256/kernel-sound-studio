# kss-vst3-worker (native)

Linux x86-64 向けの小型外部 C++ VST3 ワーカー。VST3 プラグイン
（バンドルディレクトリ `.vst3` またはモジュールファイル `.so`）を別プロセスで
ロードし、`crates/kss-plugin-host` の既存フレーム化バイナリプロトコル
（`CMD_LOAD` / `CMD_PROCESS` / `CMD_SAVE_STATE` / `CMD_LOAD_STATE` /
`CMD_SET_PARAM` / `CMD_SIMULATE_CRASH` / `CMD_SHUTDOWN`）を話す。

Rust ワークスペースは `unsafe_code = "forbid"` を維持し、C++ ABI はこの
ワーカーに隔離する。プラグインの abort/segfault は子プロセス終了として
検出され、ホスト（GUI／エンジン／テストプロセス）は巻き込まれない。

## ビルド（再現手順）

要件: `g++`（C++17）、`git`、初回のみネットワーク。`cmake` は不要。

```sh
native/vst3-worker/build.sh     # -> native/vst3-worker/kss-vst3-worker
# または
make -C native/vst3-worker
```

- ビルド成果物 `kss-vst3-worker` と SDK キャッシュ `.sdk/` は
  `.gitignore` 済み（リポジトリへバイナリをコミットしない）。
- SDK はリポジトリへ同梱せず、`build.sh` が固定 commit で取得する。
  既存の SDK チェックアウトを使う場合は `KSS_VST3_SDK_DIR=/path/to/vst3sdk`。
- SDK の固定 commit（2026-12-27 実測）:
  - `steinbergmedia/vst3sdk` `3cdf9ca5d1f5b1b21e0a86832aa4abe55607bd96`
  - `base` `fcf9da0bd27a16f7f03773a3a39822f28f5c8477`
  - `pluginterfaces` `4f547e8e102b47de4a8b8aaf343c73b700786372`
  - `public.sdk` `586dc5e6c8012c3e4b01c79389375cbe96bdb1da`

`build.sh` は取得後にサブモジュールの HEAD が上記 commit と一致することを
検証し、不一致なら失敗する。

## パス探索（Rust 側）

- ワーカー: `KSS_VST3_WORKER` → 実行ファイル隣接／祖先の `kss-vst3-worker`
  （`plugins/` 含む）→ カレントの `native/vst3-worker/kss-vst3-worker`
  → `plugins/kss-vst3-worker`
- プラグイン: `PluginDescriptor::vst3_bundle(path, name)` で作った
  ディスクリプタの `id`（バンドル／モジュールのパス）。テストでは
  `KSS_VST3_PLUGIN` で実 `sfizz.vst3` を指定する。
- VST3 以外の CLAP／参照モックは従来の `kss-plugin-worker`
  （`KSS_PLUGIN_WORKER`）／in-process モックを使い、形式別に共存する。
- `Vst3Policy` は既定 `Enabled`。`Vst3Policy::Disabled` で明示的に拒否可能。

## プロトコル詳細

- `CMD_LOAD`: `u8 format(=2)`, `u32 latency_hint`, `str id(plugin path)`,
  `bytes state` → `u32 latency_samples`。
- `CMD_PROCESS`: `u32 sample_rate`, `u16 channels(1|2)`, `u32 frames`,
  `events[]`, `f32 samples[frames*channels]` → 同長の `f32` 出力。
  `Event` は NoteOn / NoteOff を `IEventList` へ変換して `IAudioProcessor::process`
  に渡す。バスはプロセッサの出力/入力バス構成に合わせ、モノ／ステレオ要求を
  出力バス 0 から再マップする。ブロックは内部で最大 4096 フレームに分割。
- `CMD_SAVE_STATE` → 状態バイト列:
  `"KSSVST3\0"` + `u32 version(=1)` + `u32 comp_len` + component state +
  `u32 ctrl_len` + controller state。
- `CMD_LOAD_STATE` / `CMD_LOAD` の初期状態は上記ラッパーに加え、生の VST3
  component state（例: `.vststate`、sfizz の v6 セッション状態）も受け付ける
  （clap-wrapper の sfizz.vst3 は CLAP と同じ v6 状態形式）。
- `CMD_SET_PARAM`: `str key`, `f64 value(normalized 0..=1)`。
  `key` は `"<id>"` / `"param:<id>"` / `"id:<id>"` またはパラメータタイトル。
  不正キー・範囲外はエラー応答。
- `CMD_SIMULATE_CRASH` は実際に `abort()`（クラッシュ隔離テスト用）。
  `KSS_VST3_WORKER_CRASH=1` でも起動時 abort。

## ライセンス（実測と経緯）

- **現行 SDK の実測**: `vst3sdk` 固定 commit の `LICENSE.txt`（および
  `base` / `pluginterfaces` / `public.sdk` の `LICENSE.txt`）は **MIT License**
  （Copyright (c) 2026 Steinberg Media Technologies GmbH）だった。SDK README には
  「VST 3 SDK is under MIT license」「Licensing under GPLv3 and the Steinberg
  proprietary license is no longer available」と明記されている。ライセンス本文の
  写しを `THIRD_PARTY_VST3_SDK_LICENSE.txt` に置く。
- **経緯**: 以前の ADR-0006 は VST3 SDK を「GPLv3 / Steinberg デュアル」と
  記録し、方針確定まで未同梱・ロード拒否としていた。T36 で上記 MIT への
  変更を実測したため、ワーカーは SDK をビルド時取得（固定 commit）し、
  MIT 条件（著作権表示・許諾表示の同梱）で利用する。
- **プロジェクト全体のライセンス決定は要確認**: 本リポジトリの配布ライセンス
  （Apache-2.0 等）と VST3 SDK の MIT の組み合わせ、および GPLv3 で配布する
  場合の条件・Steinberg 商用ライセンスとの関係は Conductor／ユーザー確認事項と
  して残す（[ADR-0011](../../docs/decisions/0011-vst3-sdk-worker-license.md)）。
- `sfizz.vst3` は製品に同梱しない。利用者が sfizz（BSD-2-Clause）配布物から
  取得し、`KSS_VST3_PLUGIN` 等で指す。

## 制約・残課題

- Linux x86-64 のみビルド・検証済み。Windows/macOS 用ワーカーは未整備。
- 単発プロセスではなく 1 インスタンス 1 常駐プロセス（RPC）だが、GUI エディタ
  （IPlugView）は未対応。パラメータ列挙 UI・プリセット／バイパス等も未整備。
- 実プラグインは sfizz.vst3 のみ検証。多出力バス（sfizz-multi 等）はクラス選択が
  先頭 Audio Module Class のため未使用。
