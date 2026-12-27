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

要件: `g++`（C++17）、`git`、`libx11-dev`（X11 ヘッダと `libX11`、IPlugView
エディタ埋め込み用）、初回のみネットワーク。`cmake` は不要。Debian/Ubuntu では
`sudo apt-get install -y libx11-dev`（`x11proto-dev` 等は依存として導入）。
X11 ヘッダ／ライブラリが標準パスに無い場合は `KSS_X11_INCLUDE_DIR=/path/to/include`
と `KSS_X11_LIB_DIR=/path/to/libdir` で上書きできる（`build.sh` はシステムの
`X11/Xlib.h` と `libX11.so`／`libX11.so.6` を自動検出し、見つからなければ明示エラー）。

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

### Windows 向けビルド（T43、CI 検証前提）

```powershell
# Developer PowerShell for Visual Studio（または ilammy/msvc-dev-cmd 後）
pwsh native/vst3-worker/build-windows.ps1   # -> native/vst3-worker/kss-vst3-worker.exe
```

- MSVC（`cl.exe`）を使用し、X11 ヘッダ／ライブラリは不要。固定 commit の SDK を
  `native/vst3-worker/.sdk/vst3sdk`（gitignore）へ取得し、`module_win32.cpp` と
  `threadchecker_win32.cpp` を使ってビルドする。`KSS_VST3_SDK_DIR` で既存 SDK を再利用可能。
- Windows 版は**音声ワーカー専用**（LOAD/PROCESS/状態/パラメータ/プログラム/バス等）。
  エディタ（`IPlugView`）は未実装で `OPEN_EDITOR` は明示エラー、Win32 メッセージループ／
  エディタ埋め込みは残課題。
- ローカル環境は Linux のため Windows 実ビルドは未実行。GitHub Actions `windows-latest`
  でのビルド＋`--help` 確認を CI に追加済みで、push 後にログ確認する前提。macOS は対象外。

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
  に渡す。バスはプロセッサの出力/入力バス構成に合わせ、全出力バスを処理して
  モノ／ステレオ出力へ合算する（ステレオは各バス ch0→L・ch1→R、モノバスは
  複製、モノ出力は各バス平均を加算、3ch 以上は無視）。入力音声は入力バス0のみ
  使用し、Note イベントは出力バス0へ送る。ブロックは内部で最大 4096 フレームに
  分割。
- `CMD_SAVE_STATE` → 状態バイト列:
  `"KSSVST3\0"` + `u32 version(=1)` + `u32 comp_len` + component state +
  `u32 ctrl_len` + controller state。
- `CMD_LOAD_STATE` / `CMD_LOAD` の初期状態は上記ラッパーに加え、生の VST3
  component state（例: `.vststate`、sfizz の v6 セッション状態）も受け付ける
  （clap-wrapper の sfizz.vst3 は CLAP と同じ v6 状態形式）。
- `CMD_SET_PARAM`: `str key`, `f64 value(normalized 0..=1)`。
  `key` は `"<id>"` / `"param:<id>"` / `"id:<id>"` / `"param.<id>"` または
  パラメータタイトル／短縮名（UTF-8、大小文字無視）。不正キー・範囲外はエラー応答。
- `CMD_LIST_PARAMS (8)`: → `u32 count` と各パラメータ
  `u32 id, str title, str short_title, str units, i32 step_count,
  f64 default_normalized, f64 current_normalized, u32 flags`。
- `CMD_GET_PARAM_STRING (9)`: `u32 param_id` → `str`（`getParamStringByValue`）。
- `CMD_LIST_PROGRAMS (10)`: → units（`i32 id, i32 parent_id, str name,
  i32 program_list_id`）と program lists（`i32 list_id, str name, u32 count,
  [i32 index, str name]`）。`IUnitInfo` 非対応プラグインは units=0 / lists=0。
- `CMD_SELECT_PROGRAM (11)`: `u32 list_id, i32 program_index` → 空。
  program change パラメータ経由で選択。未対応・範囲外は明確なエラー。
- `CMD_SET_BYPASS (12)`: `u8 bypass` → 空。`kIsBypass` パラメータを 0/1 に設定。
  未対応プラグインは明確なエラー。
- `CMD_LIST_BUSES (13)`: → 入力バス配列と出力バス配列。各バスは
  `u32 index, str name, u32 channels, u32 bus_type, u32 flags,
  u64 speaker_arrangement`。
- `CMD_OPEN_EDITOR (14)`: 空ペイロード → `u64 x11_window_id`。
  `IEditController::createView(kEditor)` で `IPlugView` を取得し、X11 トップレベル
  ウィンドウ（タイトル `<プラグイン名> - KSS VST3 Editor`）と子 XEmbed 親
  ウィンドウを作成、`IPlugFrame` を設定して `attached(X11EmbedWindowID)` する。
  X11 イベントループと `IRunLoop`（FD ハンドラ／タイマ）は別スレッドで処理する
  ため、エディタ表示中も `PROCESS`/`SET_PARAM`/`CLOSE_EDITOR` 等のプロトコル
  ループはブロックされない。stdout はプロトコル専用で、ログは stderr のみ。
  `DISPLAY` 未設定／X11 非対応プラグイン／`createView` null／既に開いている等は
  明確なエラー応答。対応プラットフォームは `X11EmbedWindowID` のみ。
- `CMD_CLOSE_EDITOR (15)`: 空ペイロード → 空。`IPlugView::setFrame(nullptr)`、
  `removed()`、`release()` の後 X11 ウィンドウを破棄する。プラグイン本体と音声
  処理は生存し続ける。開いていなければエラー。`SHUTDOWN`／プロセス終了時も
  エディタを閉じる。クラッシュ時は X 接続切断により X サーバ側でウィンドウが消える。
- `CMD_SIMULATE_CRASH` は実際に `abort()`（クラッシュ隔離テスト用）。
  `KSS_VST3_WORKER_CRASH=1` でも起動時 abort。

## Rust ホスト API（T39）

`kss-plugin-host` の `PluginHost` に `list_parameters` / `parameter_string` /
`list_programs` / `select_program` / `set_bypass` / `list_buses` を追加。
`PluginParameterInfo`（flags 定数＋`is_bypass`/`is_program_change`/`can_automate` 等）、
`PluginProgramsInfo`、`PluginBusLayout` 等を re-export する。非対応ワーカー
（参照モック等）では `InvalidInput` の明示エラー。複数出力バスは合算方針。

## 検証実測（T39）

- `sfizz.vst3`: params=2625（id0=`Volume`、bypass id=1000、program change=16）、
  programs: units=18 / lists=16（各128）、buses: 1 stereo output（arrangement `0x3`）、
  latency=0、NoteOn peak 0.271813 / rms 0.164552、state 109 bytes。
- 他社 `sforzando.vst3`（環境変数指定時のみ、bwrap で `/opt/Plogue/Aria` を解決）:
  params=2593（bypass id=9000、param0=`MACRO_000`）、programs なし（空・選択は
  明示エラー）、buses: 1 stereo output、デフォルトは SFZ 未ロードで無音、
  state 281 bytes。sforzando の clap-wrapper は `getParamNormalized` を即時更新
  しないため、set_parameter/bypass は保存状態差分で検証する。

## エディタ（T40 / IPlugView X11 埋め込み）

- **プロトコル:** `CMD_OPEN_EDITOR (14)`（空 → `u64 x11_window_id`）／
  `CMD_CLOSE_EDITOR (15)`（空 → 空）。OPEN は `createView(kEditor)` →
  `isPlatformTypeSupported("X11EmbedWindowID")` → X11 トップレベルウィンドウ
  （タイトル `<プラグイン名> - KSS VST3 Editor`）＋子 XEmbed 親ウィンドウ作成 →
  `setFrame(IPlugFrame*)` → `attached(X11EmbedWindowID)` を行う。CLOSE は
  `setFrame(nullptr)` / `removed()` / `release()` → X11ウィンドウ破棄の順で、
  プラグイン本体と音声処理は生存させる。
- **フックとスレッド:** `IPlugFrame::resizeView` を実装し、`queryInterface` で
  `IPlugFrame` と Linux `IRunLoop` を返す。`IRunLoop` は FD ハンドラとタイマを
  受け取り、X11 イベントループとともに**別スレッド**で処理する。メインの
  stdio プロトコルループはブロックされないため、OPEN 中も PROCESS / SET_PARAM /
  LIST_PARAMS / CLOSE / SHUTDOWN が処理可能。stdout はプロトコル専用、ログは
  stderr のみ。VST3 API に `openWindow` というフックは無いため、X11 の
  `CreateNotify` 捕捉と子ウィンドウ map、XEMBED_EMBEDDED_NOTIFY で代替する。
- **要件:** `DISPLAY` が必要（X11 または XWayland）。未設定・接続不可は
  エラー応答（Rust では `PluginError::EditorUnavailable`）。対応プラットフォームは
  `X11EmbedWindowID` のみで、**ネイティブ Wayland 埋め込みは未対応**（Wayland
  環境では XWayland 経由）。オフスクリーン描画・画像取得も未対応。
  X11 ヘッダ/ライブラリは `libx11-dev` を導入するか `KSS_X11_INCLUDE_DIR` /
  `KSS_X11_LIB_DIR` で指定する（`build.sh` は標準パスを自動検出し `-lX11` でリンク）。
- **エラー:** 二重オープン、未オープンでのクローズ、`createView` null、
  X11 非対応プラグイン、`attached` 失敗、X11 window 作成失敗は明確な文字列で
  応答する。参照モック/非 VST3 ワーカーでも `EditorUnavailable` を返す。
- **テスト:** 統合テストは `DISPLAY` 未設定、`KSS_VST3_EDITOR=skip`、`xwininfo`
  不在／ディスプレイ到達不能、環境変数未設定の場合に理由を表示してスキップする。
  実 sfizz.vst3 + X11 で open_editor 成功、`xwininfo -root -tree` / `-id` による
  タイトル・子ウィンドウ確認、エディタ表示中の PROCESS/SET_PARAM/LIST_PARAMS、
  表示中クラッシュ隔離（abort でウィンドウ消滅→ホスト復旧）、close_editor 後の
  ウィンドウ消滅とプラグイン生存を検証。
- **実測（sfizz.vst3, DISPLAY=:0）:** open_editor は window `0x800001`
  （タイトル `sfizz - KSS VST3 Editor`）を返し、`xwininfo -tree` で子ウィンドウ
  `0xc00039 "sfizz"` 936x975 を確認。表示中 PROCESS は peak=0.271813 /
  rms=0.164552、params=2625、SET_PARAM 成功（param0 表示 `-7.2 dB`）。
  simulate_crash で window_gone=true・recovered=true・recovery_count=1
  （peak=0.271813 / rms=0.164552）、close_editor で window_gone=true・
  plugin_alive=true（peak=0.271813）を確認。スクリーンショット取得ツールが無い
  環境では画像取得は未実施。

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

- Linux x86-64 でローカルビルド・検証済み。Windows 用は `build-windows.ps1`（MSVC、音声ワーカー専用・X11エディタ未対応）を追加し CI 検証前提（ローカル未実行）。macOS は対象外。
- 1 インスタンス 1 常駐プロセス（RPC）。T40 で `IPlugView` エディタ（X11/XWayland の
  `X11EmbedWindowID` のみ）を実装したが、**ネイティブ Wayland 埋め込みは未対応**、
  オフスクリーン描画・画像取得・他社プラグインでのエディタ検証は未実施。
  パラメータ列挙/プログラム選択/バイパス/バス列挙の API は T39 で実装済みだが、
  それらを操作するアプリ UI（T41）とプリセットファイル直接入出力は未整備。
- 複数出力バスの合算処理は実装済みだが、実際に複数出力を持つプラグインでの検証は
  未実施。クラス選択は先頭 Audio Module Class 固定のため、`sfizz-multi` 等の
  複数出力クラスは選択できない。
- 実プラグイン検証は `sfizz.vst3` と他社 `sforzando.vst3` のみ。program list data
  経由の選択は未実装（program change パラメータ経由のみ）。sforzando の clap-wrapper
  は `getParamNormalized` を即時更新しない挙動がある。
