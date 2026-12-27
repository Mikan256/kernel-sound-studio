# 配布（Distribution）

[README](../README.md) / [アーキテクチャ](architecture.md) / [パフォーマンス](performance.md) / [手動検証チェックリスト](manual-checklist.md)

関連: [ADR-0006](decisions/0006-licensing.md) / [ADR-0007](decisions/0007-audio-engine-sfz-clap.md) / [ADR-0008](decisions/0008-sfz-playback-sfizz-render-worker.md) / [ADR-0009](decisions/0009-sfz-clap-worker-and-retro-pattern.md) / [ADR-0010](decisions/0010-distribution-and-sfizz-bundling.md)

## 1. 配布物

| 成果物 | 生成方法 | 生成タイミング |
| :--- | :--- | :--- |
| Linux tar.gz (`kernel-sound-studio-<version>-linux-x86_64.tar.gz` ＋ `.sha256`) | `scripts/package.sh linux` | Release ワークフロー（タグ `v*` push / `workflow_dispatch`） |
| Linux AppImage（任意） | `scripts/package.sh linux --appimage`（`appimagetool` が必要。無ければ SKIP して tar.gz のみ） | 同上。現状は任意成果物で Release 添付対象外 |
| Windows ZIP (`kernel-sound-studio-<version>-windows-x86_64.zip` ＋ `.sha256`) | `scripts/package.sh windows`（Windows ホスト上で実行） | 同上 |

既存の CI（`.github/workflows/ci.yml` の fmt / clippy / test / Verovio オラクル / Wayland feature チェック）とは別に、`.github/workflows/release.yml` が置かれています。タグ push 時は Linux / Windows の両成果物をビルドしてワークフロー成果物へアップロードし、両ジョブ成功後に GitHub Release へ添付します。`workflow_dispatch` では成果物のみ生成し、Release は作成しません。

ローカルでの生成手順:

```sh
# Linux（g++ があれば kss-clap-worker もソースからビルド）
scripts/package.sh linux
# sfizz も同梱したい場合（ダウンロードのみ。失敗しても SKIP して継続）
KSS_SFIZZ_RENDER=/path/to/sfizz_render KSS_SFIZZ_CLAP=/path/to/sfizz.clap scripts/package.sh linux
SFIZZ_DOWNLOAD=1 scripts/package.sh linux
# Windows（Windows ホスト上。--skip-build で事前ビルド済み exe のステージングだけも可）
scripts/package.sh windows
```

成果物は `dist/` 配下に置かれ（`.gitignore` 済み）、ステージングディレクトリ `dist/stage-<target>-x86_64/` に実行ファイル・任意の `plugins/`・任意の `bin/`・`licenses/`・`VERSION.txt` が入ります。

## 2. sfizz / CLAP ワーカーの同梱・取得方針

**方針: sfizz のバイナリはリポジトリに直接コミットしない。** 配布アーカイブへ同梱するのは、パッケージング時に取得できた場合のみであり、その場合は上流ライセンス（BSD-2-Clause）と著作権表示を `licenses/` に必ず同梱します。取得できない環境では明示的に SKIP を表示してビルド／パッケージングを継続します（SFZ 再生はその場合、アプリ側で明示エラーになるか、実 SFZ テスト／スモークが理由付きスキップになります）。

| コンポーネント | ライセンス | リポジトリ内 | 配布アーカイブ内 | 取得方法 |
| :--- | :--- | :--- | :--- | :--- |
| `kernel-sound-studio` / `kss-cli`（自前） | Apache-2.0（ワークスペース） | ソース | 実装バイナリ | `cargo build --release` |
| `kss-clap-worker`（自前 C++、`native/clap-worker/`） | Apache-2.0（ワークスペース）＋ CLAP ヘッダ MIT（`vendor/CLAP-LICENSE.txt`） | ソース＋ヘッダのみ。バイナリは `.gitignore` | Linux のみ、実行ファイル隣に同梱 | パッケージング時に `native/clap-worker/build.sh`（g++ のみ、cmake 不要）で都度ビルド。Windows ビルドは未整備（残課題） |
| `kss-vst3-worker`（自前 C++、`native/vst3-worker/`） | ワークスペースライセンス＋ VST3 SDK **MIT**（`native/vst3-worker/THIRD_PARTY_VST3_SDK_LICENSE.txt`） | ソース＋ビルドスクリプトのみ（SDK はビルド時固定 commit 取得、`.sdk/` は gitignore） | Linux は存在すれば `kss-vst3-worker` として同梱＋`licenses/VST3-SDK-MIT.txt`（`scripts/package.sh`）。Windows は未整備 | `native/vst3-worker/build.sh` でビルド、または `KSS_VST3_WORKER` でパス指定。VST3 プラグイン本体（`sfizz.vst3` 等）は同梱せずユーザー指定パス/`KSS_VST3_PLUGIN`（検証用）で読み込む |
| `sfizz_render`（sfizz 本体） | BSD-2-Clause（sfztools/sfizz） | 同梱しない | `bin/` へ任意同梱（取得時のみ）＋ `licenses/sfizz-BSD-2-Clause.txt` | `scripts/fetch-sfizz.sh`（上流 nightly 資産をダウンロード）または `KSS_SFIZZ_RENDER` でローカルパス指定 |
| `sfizz.clap`（sfizz-ui プラグイン） | BSD-2-Clause（sfztools/sfizz-ui） | 同梱しない | `plugins/sfizz.clap` へ任意同梱（取得時のみ）＋上記ライセンス | Linux は `fetch-sfizz.sh` のダウンロード資産から。Windows は上流が `.exe` インストーラ形式のみのため自動取得できず、`KSS_SFIZZ_CLAP` で実体を指定した場合のみ同梱 |
| Bravura フォント | OFL 1.1（SIL Open Font License） | `assets/fonts/` に本体＋`OFL.txt` | `licenses/Bravura-OFL.txt` | リポジトリ同梱（[score-subset §10](score-subset.md)） |
| UI 書体（Instrument Sans / IBM Plex Sans JP / JetBrains Mono） | OFL 1.1（SIL Open Font License） | `assets/fonts/` に TTF＋`OFL-IBMPlex.txt` / `OFL-InstrumentSans.txt` / `OFL-JetBrainsMono.txt` | `licenses/UI-Fonts-OFL-*.txt` | リポジトリ同梱（[design-system §4](design-system.md)） |
| CLAP ヘッダ（`vendor/clap/`） | MIT | 同梱（ヘッダのみ） | `licenses/CLAP-MIT.txt` | リポジトリ同梱 |
| Verovio / MuseScore 等の外部エングレーバ | 各上流ライセンス | 同梱しない | **同梱しない**（テスト用のみ、[ADR-0004](decisions/0004-score-engraving-from-scratch.md) / [ADR-0006](decisions/0006-licensing.md)） | CI のオラクルステップでダウンロード（失敗時はスキップ） |

`scripts/fetch-sfizz.sh` の既定ダウンロード先は上流 nightly リリース資産です（`https://github.com/sfztools/sfizz/releases/download/nightly/sfizz-programs-nightly-linux.tar.gz` / `sfizz-programs-nightly-win64.zip`、`https://github.com/sfztools/sfizz-ui/releases/download/nightly/sfizz-nightly-linux.tar.gz`）。`SFIZZ_PROGRAMS_URL` / `SFIZZ_UI_URL` で上書きできます。ダウンロード／展開に失敗した場合は `SKIP: ...` を表示して終了コード 0 とし、パッケージングは継続します。

注意:

- sfizz は nightly 資産前提であり、固定版・CLAP 状態形式の互換性は未検証です（[ADR-0007](decisions/0007-audio-engine-sfz-clap.md) / [ADR-0009](decisions/0009-sfz-clap-worker-and-retro-pattern.md) の残課題）。同梱する場合は取得元と日付を Release ノートへ記録してください。
- 利用側が事前に sfizz を用意する場合は、実行ファイル隣の `plugins/sfizz.clap`・`sfizz_render`（または `PATH`）、環境変数 `KSS_SFIZZ_CLAP` / `KSS_SFIZZ_RENDER` / `KSS_CLAP_WORKER` / `KSS_VST3_WORKER` で指定できます（`KSS_VST3_PLUGIN` は UI 入力欄初期化・検証用の任意 VST3 パス）（探索順は [README](../README.md) と `native/clap-worker/README.md` を参照）。
- Windows 向け `kss-clap-worker` のビルドは未整備です。Windows アーカイブは現状ワーカー無しであり、CLAP 経路は利用できません（`sfizz_render.exe` が同梱できた場合はそちらへフォールバックします）。

## 3. CI / Release の実行時間とキャッシュ

- `release.yml` はタグ push と手動実行のみで、通常 push / PR の CI には影響しません（既存 `ci.yml` は不変のままジョブを追加しています）。
- Rust ビルドは `Swatinem/rust-cache` でキャッシュします。Release ジョブではテストを実行せず、パッケージングに必要なリリースビルドのみ行います。
- sfizz のダウンロードは best-effort で、失敗してもジョブは失敗しません。

## 4. 検証確定（T27）

- `release.yml` の `workflow_dispatch` 実行（run 51923253130）で Linux tar.gz／Windows ZIP ジョブが成功し、両成果物がアップロードされました。取得したアーカイブは `sha256sum -c` で整合性を確認し、Linux には実行ファイル・`kss-clap-worker`・`licenses/`・取得済み sfizz バイナリ、Windows には `.exe` と `licenses/` が含まれることを一覧で確認しました。
- 通常 CI（run 51926054942／51927153814）は全ジョブ成功です。手順と関連する性能・スクリーンショット確認は [手動検証チェックリスト](manual-checklist.md) の T27 節を参照してください。
