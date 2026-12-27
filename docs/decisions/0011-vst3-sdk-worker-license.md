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
  - Windows 用ワーカーは T43 でビルドスクリプト/CI を整備（CI 検証前提、ローカル未実行）。Linux x86-64 のみローカル検証済み。macOS は対象外。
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
- Windows ワーカーの CI 検証と、他社 VST3 プラグインでの
  互換検証。
- アプリ統合（T37/T38）での VST3 ディスクリプタ生成・プロジェクト保存・
  `crates/kss-app/src/project.rs` の VST3 ブロック解除・エラー表示。


## T38 追記（2026-12-27）

- アプリ UI 統合を完了しました。DAW Inspector のプラグインラックから VST3 バンドル/`.so` パスを読み込み、`PluginDescriptor::vst3_bundle` → `PluginHost` の VST3 ワーカー経路へ接続します。プラグインカード、パラメータ適用（`set_parameter`、例: `"0"`）、状態保存/復旧/最後を削除、参照 CLAP 挿入、SFZ 操作を提供します。
- `project.rs` の v2 永続化は VST3 レコード（`format: "vst3"`、パス ID、latency、状態 Base64）を保存・復元し、破損/パス不在/worker 不在は編集を保持したまま明示エラーにします。実 `sfizz.vst3` の往復・状態復元・非無音（DAW スモーク: live peak 0.0314 / restored peak 0.3289）を確認済みです。
- `scripts/package.sh` は存在すれば `kss-vst3-worker` と MIT ライセンス写し（`licenses/VST3-SDK-MIT.txt`）を同梱します。SDK 本体・プラグイン本体は同梱しません。
- 残課題: `IPlugView` GUI エディタ、パラメータ列挙/プリセット管理 UI、OS ファイル選択ダイアログ、Windows ワーカー（macOS は対象外）、他社 VST3 バス/スピーカー構成、製品全体の配布ライセンス整合（Open Questions のまま）。

## T39 追記（2026-12-27）: パラメータ/プログラム列挙・選択・バイパス・複数バス・他社検証

- **プロトコル拡張:** `kss-vst3-worker` に `LIST_PARAMS (8)`（id/title/short_title/units/step_count/default_normalized/current_normalized/flags）、`GET_PARAM_STRING (9)`（`getParamStringByValue`）、`LIST_PROGRAMS (10)`（`IUnitInfo` の units / program lists / program names、未対応は空）、`SELECT_PROGRAM (11)`（program change パラメータ経由、未対応・範囲外は明示エラー）、`SET_BYPASS (12)`（`kIsBypass` パラメータ、未対応は明示エラー）、`LIST_BUSES (13)`（入出力バス・チャンネル数・bus type・flags・speaker arrangement）を追加しました。`IUnitHandler` / `IUnitHandler2` もホスト側で実装し、パラメータキーは id と UTF-8 タイトル/短縮名（大小文字無視）へ対応しました。既存コマンド（LOAD/PROCESS/SAVE_STATE/LOAD_STATE/SET_PARAM/SIMULATE_CRASH/SHUTDOWN）は不変です。
- **Rust API:** `PluginHost` へ `list_parameters` / `parameter_string` / `list_programs` / `select_program` / `set_bypass` / `list_buses` を追加し、`PluginParameterInfo`（flags 定数と `is_bypass` / `is_program_change` / `can_automate` 等）、`PluginProgramsInfo` / `PluginUnitInfo` / `PluginProgramList` / `PluginProgram`、`PluginBusInfo` / `PluginBusLayout`（`is_multi_output` 等）を追加・re-export しました。参照モック等では `InvalidInput` で明示エラーになります。T40（`IPlugView`）・T41（OSダイアログ、パラメータ/プリセット UI）が利用できる API です。
- **複数出力バスの扱い:** プロトコル出力はモノ/ステレオの単一インターリーブのため、**全出力バスを処理して合算**します。ステレオは各バス ch0→L / ch1→R（モノバスは複製）、モノは各バスのチャンネル平均を加算します。3ch 以上は無視し、入力はバス0のみ使用、Note は出力バス0へ送ります。`LIST_BUSES` で全構成を報告します。複数出力バスを実際に持つプラグインでの合算は未実測です。
- **実測（sfizz.vst3）:** latency=0、peak=0.271813 / rms=0.164552（NoteOn 非無音）、state 109 bytes（保存→復元・決定性・クラッシュ回復）。params=2625（id0=`Volume`、display `"0.0 dB"`、bypass id=1000、program change params=16）、programs: units=18 / lists=16（各128、先頭 `Program Changes` / `Program 1`）、buses: inputs=0 / outputs=1（`Output`, 2ch, stereo arrangement `0x3`, multi=false）。program 選択・bypass ON/OFF の normalized 即時反映を確認しました。
- **実測（他社: sforzando）:** 環境変数指定時のみ実行する追加検証で、bwrap により `/opt/Plogue/Aria` 依存を解決してロードしました。params=2593（bypass id=9000/`Bypass`、param0=`MACRO_000`）、programs: units=0 / lists=0（`select_program` は明示エラー）、buses: inputs=0 / outputs=1（`Stereo Output`, 2ch, stereo `0x3`）、デフォルトは SFZ 未ロードで無音（peak=0.0）。state 281 bytes の保存→復元、および set_parameter/bypass による保存状態変化を確認しました（sforzando の clap-wrapper は `getParamNormalized` を即時更新しないため、設定確認は状態差分で行い、この差異は制約として記録）。
- **残課題:** T40 `IPlugView` GUI エディタ、T41 OS ファイル選択ダイアログ／パラメータ・プリセット管理 UI、Windows 向けワーカー（macOS は対象外）、複数出力バス実機プラグインでの合算検証、program list data 経由の選択（現状 program change パラメータ経由）、プリセットファイル直接入出力、sforzando の getParamNormalized 非即時挙動の扱い。製品全体の配布ライセンス整合は Open Questions のままです。

## T40 追記（2026-12-27）: VST3 IPlugView GUI エディタのホスト対応

- **決定:** `kss-vst3-worker` に `CMD_OPEN_EDITOR (14)` / `CMD_CLOSE_EDITOR (15)` を追加し、`IEditController::createView(kEditor)` → `IPlugView::setFrame(IPlugFrame*)` → `attached(X11EmbedWindowID)` を X11 トップレベルウィンドウ＋子 XEmbed 親ウィンドウ上で実装しました。OPEN は `u64 x11_window_id` を返し、タイトルは `<プラグイン名> - KSS VST3 Editor`。CLOSE は `setFrame(nullptr)`／`removed()`／`release()` 後に X11 ウィンドウを破棄し、プラグイン本体と音声処理は生存させます。`SHUTDOWN`／終了時も確実に閉じます。
- **フックと非同期性:** `IPlugFrame::resizeView`、Linux `IRunLoop`（FD ハンドラ／タイマ）を実装し、X11 イベントループと合わせて**別スレッド**で処理します。メインの stdio プロトコルループはブロックされないため、エディタ表示中も PROCESS / SET_PARAM / LIST_PARAMS / CLOSE / SHUTDOWN が動作します。stdout はプロトコル専用、ログは stderr のみ。VST3 には `openWindow` フックが無いため、X11 `CreateNotify` 捕捉・子ウィンドウ map・`XEMBED_EMBEDDED_NOTIFY` で代替します。
- **Rust API／エラー:** `PluginHost::open_editor(&mut self, id) -> Result<u64>`、`close_editor(&mut self, id) -> Result<()>` を追加し、失敗は `PluginError::EditorUnavailable` としました。参照モック等の非 VST3 ワーカーも同エラーで明示的に失敗します。`DISPLAY` 未設定・接続不可、二重オープン、未オープンクローズ、X11 非対応プラグイン、`createView` null は明確なエラーです。
- **ビルド／CI:** ワーカーは `-lX11` をリンクし、`build.sh` がシステムの X11 ヘッダ/ライブラリを自動検出（または `KSS_X11_INCLUDE_DIR` / `KSS_X11_LIB_DIR` で上書き）します。CI の apt 手順に `libx11-dev` を追記しました。X11 ライブラリはシステム依存として動的リンクし、VST3 SDK と同様にリポジトリへバイナリ同梱しません。
- **実測（sfizz.vst3, X11/XWayland）:** `DISPLAY=:0` で open_editor 成功、window `0x800001`、タイトル `sfizz - KSS VST3 Editor`、`xwininfo -root -tree` で存在確認、`xwininfo -tree` で子ウィンドウ `0xc00039 "sfizz"` 936x975 を確認しました。表示中の PROCESS は peak=0.271813 / rms=0.164552、params=2625、SET_PARAM 成功（param0 表示 `-7.2 dB`）。表示中に `simulate_crash` するとウィンドウが消滅し、ホストは復旧（recovered=true, recovery_count=1, peak=0.271813 / rms=0.164552）。復旧後に再オープンし、close_editor でウィンドウ消滅・root tree から除去・プラグイン生存（peak=0.271813）を確認しました。統合テストは `DISPLAY` なし／`KSS_VST3_EDITOR=skip`／`xwininfo` 不在／到達不能時に理由付きスキップします。
- **制約・残課題:** 対応プラットフォームは `X11EmbedWindowID` のみで、Wayland 環境では **XWayland 経由**で動作します。**ネイティブ Wayland 埋め込みは未対応**、オフスクリーン描画・画像取得も未対応です。T40 はワーカー／ホスト境界の API までで、T41 のアプリ UI 統合（ウィンドウ ID の受け渡し・配置・OS ダイアログ・パラメータ/プリセット管理）、他社プラグイン（sforzando 等）のエディタ検証、Windows ワーカー（macOS は対象外）、スクリーンショット取得は残課題です。


## T41 追記（2026-12-27）

- UI 仕上げ: プラグインラックへ OS パス選択（`cx.prompt_for_paths`、`.so`→`.vst3` バンドル正規化）、検索付きパラメータ一覧（遅延表示/最大 48 件/内部スクロール、−/＋/数値適用、PGM/BYP/LIST/RO/AUTO フラグ）、プログラムリスト選択＋番号読込、ユーザープリセット（`KSS_PRESET_DIR`／XDG data の `presets.json`、Base64 状態、破損非上書き）、X11/XWayland のエディタ開閉（window id 表示、`DISPLAY` 必須、プロファイル切替/削除/終了で自動クローズ）を追加しました。
- テスト: `crates/kss-app/tests/vst3_ui.rs`（実 sfizz.vst3 で params 2625・programs 16/2048・preset 往復・editor 実 X11 開閉・v2 往復）、`preset.rs` 単体テスト、DAW スモークの vst3 拡張を追加。Wayland ネイティブ VST3 GUI と GPUI 埋め込みは未対応（X11/XWayland 固定）で、Windows ワーカー・他社 VST3 検証は継続課題です（macOS は対象外）。

## T43 追記（2026-12-27）: 配布・クロスプラットフォーム検証（VST3 worker同梱／Windowsビルド／AppImage）

- **Linux配布物:** `scripts/package.sh linux --appimage` で `dist/kernel-sound-studio-0.1.0-linux-x86_64.tar.gz` と `.AppImage` を実生成しました。tar.gz には `kss-vst3-worker`、`kss-clap-worker`、`bin/sfizz_render`、`plugins/sfizz.clap`、`licenses/VST3-SDK-MIT.txt`、`licenses/CLAP-MIT.txt`、`licenses/sfizz-BSD-2-Clause.txt`、`licenses/Bravura-OFL.txt`、UI フォント OFL 3 本（IBMPlex / InstrumentSans / JetBrainsMono）が含まれます。全バイナリの `ldd` に `not found` なし、抽出版 `--version`／スモーク成功、抽出版 `kss-vst3-worker` 単体で実 `sfizz.vst3` の非無音 PROCESS（peak=0.271813 / rms=0.164552）を確認しました。既存の手順・詳細は [docs/distribution.md](../../docs/distribution.md) を参照。
- **AppImage:** `appimagetool`（GitHub AppImage continuous release の x86_64 AppImage）を取得して `APPIMAGETOOL` に指定し、`APPIMAGE_EXTRACT_AND_RUN=1` 対応も追加して実生成しました。`--version` と外部パス環境変数なしのスモーク（同梱の `sfizz_render`/`sfizz.clap` を使用、VST3 は未指定でスキップ）が成功。AppStream メタデータ・実アイコン整備は未実施（1x1 プレースホルダー、`appstreamcli` 警告あり）。
- **Windows向け整備:** `native/vst3-worker/build-windows.ps1`（MSVC、固定 commit の VST3 SDK を `module_win32.cpp`/`threadchecker_win32.cpp` でビルド、X11不要、**音声ワーカー専用**で `OPEN_EDITOR` は明示エラー）と `native/clap-worker/build-windows.ps1`（`LoadLibraryA`/`GetProcAddress`）を追加。`ci.yml` の `windows-latest` に MSVC セットアップ＋両ワーカーのビルド／存在確認／`--help` ステップ、`release.yml` の Linux/Windows ジョブにワーカービルド／AppImage best-effort を追加しました。**ローカル環境（Linux）では Windows ビルドは未実行**で、push 後の GitHub Actions `windows-latest` ログで検証する前提です。Windows エディタ（Win32 メッセージループ）は未実装、Windows 実機での GUI/音声/VST3 動作は手動チェックリストに残します。
- **macOS:** プロジェクト対象外（Linux/Windows のみ）とし、T40/T43 の残課題から外しました。
- **制約・残課題:** GitHub Actions の T43 変更後の実実行結果は push 後に確認が必要。AppImage の AppStream/アイコン/デスクトップ統合、Windows の VST3 エディタ・実機検証、Windows CI での初回 SDK 取得時間と失敗時ログ確認、`sfizz.vst3` 等プラグイン本体は非同梱（ユーザー指定）のまま。VST3 SDK の MIT ライセンス方針自体は変わらず、プロジェクト全体の配布ライセンス整合は Open Questions のままです。
