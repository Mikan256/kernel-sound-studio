# 配布（Distribution）

[README](../README.md) / [アーキテクチャ](architecture.md) / [パフォーマンス](performance.md) / [手動検証チェックリスト](manual-checklist.md)

関連: [ADR-0006](decisions/0006-licensing.md) / [ADR-0007](decisions/0007-audio-engine-sfz-clap.md) / [ADR-0008](decisions/0008-sfz-playback-sfizz-render-worker.md) / [ADR-0009](decisions/0009-sfz-clap-worker-and-retro-pattern.md) / [ADR-0010](decisions/0010-distribution-and-sfizz-bundling.md) / [ADR-0011](decisions/0011-vst3-sdk-worker-license.md)

## 0. 対象プラットフォーム

本プロジェクトの対象は **Linux（x86-64、Wayland/X11）と Windows（x86-64）**です。
**macOS はプロジェクト対象外**（配布物・ワーカービルドの対象外）とし、残課題には含めません。
Linux の VST3 GUI エディタは X11/XWayland の `X11EmbedWindowID` のみ対応で、
ネイティブ Wayland 埋め込みは未対応です。

## 1. 配布物と生成方法

| 成果物 | 生成方法 | 生成タイミング |
| :--- | :--- | :--- |
| Linux tar.gz (`kernel-sound-studio-<version>-linux-x86_64.tar.gz` ＋ `.sha256`) | `scripts/package.sh linux` | Release ワークフロー（タグ `v*` push / `workflow_dispatch`） |
| Linux AppImage（任意） | `scripts/package.sh linux --appimage`（`APPIMAGETOOL` または `PATH` の `appimagetool` が必要。無ければ SKIP して tar.gz のみ） | 同上（Release では best-effort で取得） |
| Windows ZIP (`kernel-sound-studio-<version>-windows-x86_64.zip` ＋ `.sha256`) | `scripts/package.sh windows`（Windows ホスト上で実行） | 同上 |

`.github/workflows/release.yml` は Linux ジョブで `native/vst3-worker/build.sh` を実行し
（Linux 依存に `libx11-dev` を含む）、Windows ジョブで `ilammy/msvc-dev-cmd` の後に
`native/clap-worker/build-windows.ps1` と `native/vst3-worker/build-windows.ps1` を実行してから
`scripts/package.sh` でパッケージングします。Workflow の YAML 構文はローカルで検証済みですが、
GitHub Actions 上での Linux/Windows 実実行は push 後に確認が必要です（残課題）。

ローカルでの生成手順:

```sh
# Linux: VST3 worker を先にビルド（X11 開発ヘッダが必要）
# システムに libx11-dev が無い場合は KSS_X11_INCLUDE_DIR / KSS_X11_LIB_DIR を指定
native/vst3-worker/build.sh
# SDK キャッシュを再利用する場合は KSS_VST3_SDK_DIR を指定

# sfizz と VST3 worker も同梱して Linux 成果物を生成
KSS_SFIZZ_RENDER=/path/to/sfizz_render \
KSS_SFIZZ_CLAP=/path/to/sfizz.clap \
KSS_VST3_WORKER="$PWD/native/vst3-worker/kss-vst3-worker" \
APPIMAGETOOL=/path/to/appimagetool-x86_64.AppImage \
scripts/package.sh linux --appimage

# sfizz の download を試す場合（失敗しても SKIP で継続）
SFIZZ_DOWNLOAD=1 scripts/package.sh linux

# Windows（Windows ホスト上、MSVC 環境。--skip-build で事前ビルド済み exe のみ stage 可）
pwsh native/clap-worker/build-windows.ps1
pwsh native/vst3-worker/build-windows.ps1
scripts/package.sh windows
```

`scripts/package.sh` は Linux で `kss-clap-worker` をソースから都度ビルドします。
Windows では事前ビルドされた `native/clap-worker/kss-clap-worker.exe` と
`native/vst3-worker/kss-vst3-worker.exe` が存在すれば ZIP に同梱します（無ければ SKIP 表示）。
成果物は `dist/` 配下（gitignore 済み）に置かれ、ステージングは
`dist/stage-<target>-x86_64/` です。

## 2. 同梱コンポーネントとライセンス

**方針: sfizz のバイナリとビルド済みネイティブワーカーはリポジトリにコミットしない。**
パッケージング時に取得／ビルドできたものだけを同梱し、ライセンス写しを `licenses/` に
必ず入れます。取得できない環境では `SKIP: ...` を表示して継続します。

| コンポーネント | ライセンス | リポジトリ内 | 配布アーカイブ内 | 取得／ビルド方法 |
| :--- | :--- | :--- | :--- | :--- |
| `kernel-sound-studio` / `kss-cli`（自前） | Apache-2.0（ワークスペース） | ソース | 実装バイナリ | `cargo build --release` |
| `kss-clap-worker`（自前 C++、`native/clap-worker/`） | ワークスペース＋ CLAP ヘッダ MIT | ソース＋ヘッダのみ | Linux: `kss-clap-worker`、Windows: `kss-clap-worker.exe`（存在時）＋`licenses/CLAP-MIT.txt` | Linux: `native/clap-worker/build.sh`（g++、cmake 不要）。Windows: `native/clap-worker/build-windows.ps1`（MSVC、`LoadLibraryA`/`GetProcAddress`） |
| `kss-vst3-worker`（自前 C++、`native/vst3-worker/`） | ワークスペース＋ VST3 SDK **MIT**（固定 commit 取得） | ソース＋スクリプトのみ（SDK `.sdk/` は gitignore） | Linux: `kss-vst3-worker`、Windows: `kss-vst3-worker.exe`（存在時）＋`licenses/VST3-SDK-MIT.txt` | Linux: `native/vst3-worker/build.sh`（`-lX11`、X11 ヘッダ必要）。Windows: `native/vst3-worker/build-windows.ps1`（MSVC、X11 不要、音声ワーカー専用） |
| `sfizz_render`（sfizz 本体） | BSD-2-Clause | 同梱しない | `bin/` へ任意同梱＋`licenses/sfizz-BSD-2-Clause.txt` | `scripts/fetch-sfizz.sh` または `KSS_SFIZZ_RENDER` |
| `sfizz.clap`（sfizz-ui プラグイン） | BSD-2-Clause | 同梱しない | `plugins/sfizz.clap` へ任意同梱＋上記ライセンス | Linux は fetch または `KSS_SFIZZ_CLAP`。Windows は上流が `.exe` インストーラのみのため手動指定時のみ |
| `sfizz.vst3` 等の VST3 プラグイン本体 | 各プラグインのライセンス | 同梱しない | **同梱しない**（ユーザーが `KSS_VST3_PLUGIN`／UI で指定） | 利用者側で用意 |
| フォント（Bravura / UI 書体 3 本: Instrument Sans / IBM Plex Sans JP / JetBrains Mono） | OFL 1.1 | `assets/fonts/` に本体＋OFL | `licenses/Bravura-OFL.txt`、`licenses/UI-Fonts-OFL-IBMPlex.txt`、`-InstrumentSans.txt`、`-JetBrainsMono.txt` | リポジトリ同梱 |
| CLAP ヘッダ（`vendor/clap/`） | MIT | 同梱（ヘッダのみ） | `licenses/CLAP-MIT.txt` | リポジトリ同梱 |
| Verovio / MuseScore 等の外部エングレーバ | 各上流ライセンス | 同梱しない | **同梱しない**（テスト用のみ） | CI のオラクルステップでダウンロード（失敗時スキップ） |

VST3 SDK の現行固定 commit の `LICENSE.txt` は MIT（Copyright (c) 2026 Steinberg Media
Technologies GmbH）です。SDK 自体はリポジトリに同梱せず、ビルドスクリプトが固定 commit で
取得します。プロジェクト全体の配布ライセンスとの整合・GPLv3/Steinberg ライセンス論点は
[ADR-0011](decisions/0011-vst3-sdk-worker-license.md) の Open Questions に残します。

`scripts/fetch-sfizz.sh` の既定ダウンロード先は上流 nightly 資産です。ダウンロード／展開に
失敗した場合は `SKIP: ...` を表示して終了コード 0 とし、パッケージングを継続します。
nightly 資産前提であり固定版・状態互換は未検証のため、同梱時は取得元と日付を Release ノートへ
記録してください。利用者が sfizz を用意する場合、実行ファイル隣の `plugins/sfizz.clap`・
`bin/sfizz_render`（または `PATH`）、環境変数 `KSS_SFIZZ_CLAP` / `KSS_SFIZZ_RENDER` /
`KSS_CLAP_WORKER` / `KSS_VST3_WORKER` で指定できます（`KSS_VST3_PLUGIN` は検証用）。

## 3. Linux 配布物の生成・展開検証結果（T43）

実行: `KSS_SFIZZ_RENDER=... KSS_SFIZZ_CLAP=... KSS_VST3_WORKER=... APPIMAGETOOL=... scripts/package.sh linux --appimage`（`--appimage` 付き、リリースビルド込み）→ 終了コード 0。

| 成果物 | サイズ | SHA-256（T43検証時の実測値。ドキュメント更新や再生成で変わりうる参考値） |
| :--- | :--- | :--- |
| `dist/kernel-sound-studio-0.1.0-linux-x86_64.tar.gz` | 32,506,660 bytes（約 31.0 MiB、展開時 約 67 MB） | `0c500aeda7f58598733cfd50bd31591748f1dc7c7f86cf6264a87ad9ae01449e` |
| `dist/kernel-sound-studio-0.1.0-linux-x86_64.AppImage` | 30,640,632 bytes（約 29.2 MiB） | `e93cb8d7727b8f1608dba23f8082af707bcb4bb46dd44a131255d01d698b0456` |

> SHA-256 は再生成のたびに変化しうる参考値です（タイムスタンプ・ドキュメント内容を含むため）。
> 検証時は配布物と同時に生成される `.sha256` と `sha256sum` の実測値を照合してください。

tar.gz 展開検査（`stage-linux-x86_64/`）:
- 実行ファイル: `kernel-sound-studio`（--version 成功: `Kernel Sound Studio 0.1.0`）、`kss-cli`
- ネイティブワーカー: **`kss-vst3-worker` 同梱**（`--help` 成功、実行ファイル隣接配置）、
  `kss-clap-worker`（`--help` 成功）
- sfizz 同梱: `bin/sfizz_render`、`plugins/sfizz.clap`
- ライセンス: **`licenses/VST3-SDK-MIT.txt`**、`licenses/CLAP-MIT.txt`、
  `licenses/sfizz-BSD-2-Clause.txt`、`licenses/Bravura-OFL.txt`、
  **UI フォント OFL 3 本**（`UI-Fonts-OFL-IBMPlex.txt` / `-InstrumentSans.txt` / `-JetBrainsMono.txt`）、
  `licenses/DISTRIBUTION.md`
- `ldd`: `kernel-sound-studio` / `kss-cli` / `kss-clap-worker` / `kss-vst3-worker` /
  `bin/sfizz_render` のすべてで `not found` なし。
- 抽出した `kernel-sound-studio --smoke --profile retro`（`KSS_AUDIO_OUTPUT=null`）: 成功
  （`retro ok`, `has_error=false`, elapsed 約 605ms）。
- 抽出した `kss-vst3-worker` 単体で実 `sfizz.vst3` をロード→NoteOn 合成: LOAD 成功
  （latency=0）、PROCESS 成功 **peak=0.271813 / rms=0.164552**（非無音）。

AppImage 生成・起動確認:
- `appimagetool`（GitHub AppImage continuous release の x86_64 AppImage）を取得し、
  `APPIMAGETOOL=<path>` で実行。`APPIMAGE_EXTRACT_AND_RUN=1` で FUSE 非依存にも対応。
  生成時の `appstreamcli` / AppStream メタデータ警告は出るが AppImage は生成成功。
- AppRun は `$APPDIR/bin` と `$APPDIR` を `PATH` に追加し `$APPDIR/kernel-sound-studio` を起動。
  AppDir 直下に実行ファイル・ワーカー・`plugins/`・`bin/`・`licenses/` を配置。
- `AppImage --version`: `Kernel Sound Studio 0.1.0 (gpui=0.3.0 / gpui-component=1.1.0)` 成功。
- 環境変数で外部パスを指定しないクリーンな状態で
  `KSS_AUDIO_OUTPUT=null AppImage --smoke --profile retro`: 成功。
  ログで `sfizz_render` が AppImage 内のマウント先 `.../bin/sfizz_render`、`sfizz.clap` が
  同梱経路（CLAP worker）から解決されていることを確認。VST3 は `KSS_VST3_PLUGIN` 未設定のため
  理由付きスキップ表示。アイコンは 1x1 PNG プレースホルダー、AppStream メタデータ未整備が制約。

AppImage 再現手順:
1. `https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage` を取得して `chmod +x`（ネットワーク・取得可否は環境依存。取得不可時は SKIP で tar.gz が主成果物）。
2. 先に `native/vst3-worker/build.sh` で `kss-vst3-worker` を用意し、sfizz を環境変数で指定。
3. `APPIMAGETOOL=/path/to/appimagetool-x86_64.AppImage scripts/package.sh linux --appimage`。
4. 生成物 `dist/kernel-sound-studio-<version>-linux-x86_64.AppImage` を
   `--version` または `KSS_AUDIO_OUTPUT=null ... --smoke --profile retro` で確認。

## 4. Windows 向けビルド整備（T43）

- **VST3 worker（Windows、音声ワーカー）**: `native/vst3-worker/build-windows.ps1` を追加。
  MSVC（`cl.exe`）で、固定 commit の VST3 SDK（`base` / `pluginterfaces` / `public.sdk`）を
  `native/vst3-worker/.sdk/vst3sdk`（gitignore）へ取得し、`module_win32.cpp` /
  `threadchecker_win32.cpp` を含めて `kss-vst3-worker.exe` をビルドする。X11ヘッダ・ライブラリは
  不要。**Windows ではエディタ（`IPlugView`）は未実装**で、`OPEN_EDITOR` は明示的なエラー
  （音声ワーカーとして PROCESS/状態/パラメータ等は通常動作）、Win32 メッセージループ／
  エディタ埋め込みは将来課題。
- **CLAP worker（Windows）**: `native/clap-worker/build-windows.ps1` を追加。`kss_clap_worker.cpp`
  のライブラリロードを `#if defined(_WIN32)` で `LoadLibraryA` / `GetProcAddress` / `FreeLibrary`
  に切り替え、CLAP ヘッダ（同梱 MIT）だけで `kss-clap-worker.exe` をビルド可能。
- **CI**: `.github/workflows/ci.yml` の `check`（`windows-latest`）に
  `ilammy/msvc-dev-cmd@v1` で MSVC 環境を設定した後、両 worker をビルドして存在確認と
  `--help` 実行を行うステップを追加。`.github/workflows/release.yml` の Windows ジョブでも
  同様にビルドし、`scripts/package.sh windows` が `.exe` とライセンスを ZIP に同梱できるようにした。
- **検証状態**: ローカル環境は Linux のため Windows ビルドは**未実行**。GitHub Actions
  `windows-latest` での検証を前提とし、push 後に CI ログ（MSVC ビルドと `--help`）を確認する
  必要があります。Windows 実機での起動・VST3 プラグインロード・監査は
  [手動検証チェックリスト](manual-checklist.md) の T43 節に記載しています。
- **制約**: Windows 版 VST3 エディタ未対応。Windows 自動取得の `sfizz.clap` は上流が
  `.exe` インストーラのみのため未取得。`scripts/package.sh windows` の実行自体は Windows ホスト
  が必要（Linux からクロスパッケージは行わない）。

## 5. 既知の制約・残課題（T43時点）

- Linux AppImage は生成・起動確認済みだが、AppStream メタデータ・実アイコン・デスクトップ統合の
  整備は未実施（`appstreamcli` 警告は許容）。
- AppImage の FUSE 非依存実行は `APPIMAGE_EXTRACT_AND_RUN=1` で行う。FUSE が使える環境では
  通常実行可能。
- Windows ネイティブビルドは CI 検証待ち（ローカル未実行）。Windows 実機での GUI/音声確認は
  手動チェック項目。
- VST3 worker の Windows エディタ（Win32 メッセージループ）、Windows CLAP/VST3 実機検証、
  実 sfizz.vst3 を使った Windows パッケージの動作確認は未達。
- macOS は対象外（Linux/Windows のみ）。
- `sfizz.vst3` 等の VST3 プラグイン本体は同梱せず、ユーザーがパス指定で読み込む。
- プロジェクト全体の配布ライセンス確定（VST3 SDK MIT との整合）は
  [ADR-0011](decisions/0011-vst3-sdk-worker-license.md) の Open Questions のまま。

## 6. 検証確定（T27 の経緯）

T27 時点の Release ワークフロー実行（run 51923253130）で Linux tar.gz／Windows ZIP の生成・
アップロードを確認し、通常 CI（run 51926054942／51927153814）も全ジョブ成功でした。
T27 当時は Windows ネイティブワーカー未整備・AppImage 任意成果物でしたが、T43 で Linux の
VST3 worker 同梱・AppImage 実生成・Windows worker ビルド整備と CI 追加を行いました。
最新の GitHub Actions 実結果は push 後に確認してください。
