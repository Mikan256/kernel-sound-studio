# ADR-0007: 音声エンジンと SFZ/CLAP 統合（sfizz スパイク結果）

- Status: Accepted
- Date: 2026-12-26

関連: [アーキテクチャ](../architecture.md) / [ADR-0002](0002-compile-time-container-profiles-external-worker.md) / [ADR-0003](0003-gpui-stack-wayland-no-webview.md) / [ADR-0006](0006-licensing.md) / [ロードマップ](../roadmap.md) / [README](../../README.md)

## Context

T4 では、GPUI 非依存の共通エンジン（`kss-engine`）とヘッドレスレンダ CLI（`kss-cli`）を実装し、その先で SFZ 再生をどう扱うかを決める必要があります。候補は sfizz ライブラリの直結と CLAP ホスト経由の 2 方式です。ADR-0002 の「重処理のみ外部 Worker」および ADR-0006 の「sfizz・CLAP のライセンスはスパイク前に確認する」という方針に従い、採用判断の前に Linux/Windows での入手性、ライセンス、非無音レンダ、クラッシュ・異常系挙動をスパイクで確認しました。

スパイク用の取得物・最小 CLAP ホストはワークスペース外の一時ディレクトリに置き、製品ワークスペースには外部 C/C++ 依存を持ち込んでいません。

## Decision

- T4 の CLI／オフラインレンダは、外部依存なしの純 Rust 共通エンジンで完結させます。SFZ は T4 ではヘッドレス統合スパイクまでとし、製品経路への採用は T6 で判断します。
- ライセンス確認の結果、**sfizz（本体・sfizz_render）は BSD-2-Clause**、**sfizz-ui（CLAP/VST3/LV2 プラグイン）は BSD-2-Clause**、**CLAP 規格ヘッダは MIT License** です。いずれも Apache-2.0 の OSS 配布と両立し、採用時は各 LICENSE の著作権表示・条件を同梱します。
- **libsfizz の直結は見送ります。** Linux の配布物は実行ファイル中心で `libsfizz` 開発パッケージが環境の apt に無く、環境に CMake もありません。直結するには CMake/C++ によるソースビルドと FFI（または別プロセスヘルパー）が必要で、Rust ワークスペースの `unsafe_code = "forbid"` とも衝突するため、そのままクレート依存にはできません。
- **CLAP ホスト経由を T6 以降の有望な統合経路とします。** 単一 ABI で Linux/Windows のプラグイン配布物が揃い、ライセンス上も扱いやすいためです。ただし **CLAP はホストと同一プロセスで動作する** ため、プラグイン自体の segfault/abort はホストプロセスを巻き込みます。T6 では ADR-0002 の外部 Worker 方針に沿って、**CLAP ホストを別プロセス隔離** して実装する方針とします。
- スパイク詳細（sfizz / sfizz-ui / CLAP の入手性、非無音レンダ実測、クラッシュ・異常系挙動、残ブロッカー）は本 ADR に記録します。

## Consequences

- 良い点:
  - T4 のエンジン・CLI・ゴールデン WAV テストは外部依存なしで再現可能になり、ライセンスやプラットフォーム差の影響を受けません。
  - sfizz・sfizz-ui・CLAP のライセンスと Linux での動作、CLAP の状態ロードとオフラインレンダが実測で確認できました。
  - T6 のプラグインホスト方針（CLAP をプロセス隔離 Worker で動かす）が明確になりました。
- トレードオフ:
  - SFZ 再生の製品統合は T6 以降へ先送りされ、T4 では sfizz 音源を製品 CLI から鳴らせません。
  - `sfizz.clap` は nightly ビルドであり固定リリースではなく、CLAP 状態は SFZ パスを含む内部バイナリ形式（スパイク時点で v6）なので、ホスト側のパス解決と形式追従が必要です。
  - CLAP ホストをプロセス隔離すると、IPC・状態同期・終了処理の実装コストが増えます。

### スパイク詳細: 取得性・ライセンス（Linux / Windows）

- **sfizz（SFZ エンジン本体・`sfizz_render`）**: `sfztools/sfizz` 1.2.3 / nightly。
  ライセンスは **BSD-2-Clause**（上流 `LICENSE` で確認）。Linux は
  `sfizz-programs-nightly-linux.tar.gz` に `sfizz_render` 等の実行ファイルが同梱され、
  x86_64 でそのまま動作した。Windows は `sfizz-programs-nightly-win64.zip` に
  `sfizz_render.exe` 等が同梱されることを確認した（**Windows 実機実行は未検証**）。
  ソース tar（`sfizz-1.2.3.tar.gz`）には CMake と vendored deps が必要。Debian trixie の
  apt キャッシュには sfizz 開発パッケージが無く、環境に `cmake` も無いため、
  `libsfizz` を Rust ワークスペースへ直結するビルドは行っていない。
  （ワークスペースは `unsafe_code = "forbid"` のため、C FFI 自体も別プロセス／別クレート
  境界が前提になる。）
- **sfizz-ui（CLAP/VST3/LV2 プラグイン）**: `sfztools/sfizz-ui` nightly（プラグイン
  version `2.0.0-dev-6809c7a`）。プロジェクトライセンスは **BSD-2-Clause**。
  Linux の `sfizz-nightly-linux.tar.gz` に `sfizz.clap`（および `.lv2` / `.vst3`）が
  同梱され、Windows は `sfizz-nightly-win64.exe` インストーラが公開されている。
  Linux で `sfizz.clap` を実ロードしてレンダまで確認した。**Windows 実機は未検証**。
  なお VST3 SDK／ラッパー由来部分の条件は [ADR-0006](0006-licensing.md) の VST3 方針
  と切り分けて扱い、今回の CLAP 経路のみ確認対象とした。
- **CLAP 規格ヘッダ**: `free-audio/clap`、**MIT License**。スパイクホストのコンパイルに
  のみ使用し、製品へは未同梱。
- 結論として **sfizz（BSD-2-Clause）・sfizz-ui（BSD-2-Clause）・CLAP（MIT）** はいずれも
  Apache-2.0 の OSS 配布と両立する。採用時は各 LICENSE の著作権表示・条件を同梱する。

### スパイク詳細: 非無音レンダ（Linux 実測）

テスト用に 48 kHz / 0.5 秒 / 440 Hz 正弦波の単チャンネル WAV と、`sample=test.wav` を
鳴らす 1 リージョンの SFZ、note 60（120 BPM で 480 tick）の SMF を用意した。

- **ライブラリ直結（`sfizz_render`）**:
  `sfizz_render --sfz test.sfz --midi test.mid --wav out.wav --samplerate 48000`
  → 48 kHz / 2ch / PCM16 / **25,600 frames**、peak **3,262**（≈0.09955）、
  RMS **2,233.03**（int16 全サンプル、≈0.06815 正規化）で非無音。
- **CLAP ホスト（最小 C++ ホスト、`clap.state` で SFZ パスをロード）**:
  `clap_entry` → `clap.plugin-factory` → plugin id `tools.sfz.sfizz` を生成し、
  `CLAP_RENDER_OFFLINE`、48 kHz / 48,000 frames 中 frame 0 に NoteOn(60, 100/127)、
  frame 12,000 に NoteOff。出力は **peak 0.099564 / RMS 0.049798**（ステレオ RMS）で
  非無音、`state_save=true`（132 bytes）、正常終了（exit 0）。オーディオ出力は
  stereo 2ch、note input port 1 を確認。
  CLAP の状態は SFZ パスを含む内部バイナリ形式（v6）で、ホスト側がパスを解決して
  `state_load` に渡す必要がある点、負荷時に worker スレッドを介する点を確認した。

### スパイク詳細: クラッシュ・異常系挙動（Linux 実測）

- CLAP ホストで **存在しない SFZ パス** を状態に与える: `state_load=true` を返しつつ
  ログに `Failed to load SFZ file`、exit 0、24,000 frames は完全無音（peak/rms 0）、
  クリーン終了。クラッシュ・ハングなし。
- **不正な SFZ（未知オペコード・存在しないサンプル）**: 警告ログのみで exit 0、
  無音レンダ、クリーン終了。クラッシュなし。
- `sfizz_render` に存在しない SFZ を与えると終了コード 255 でエラー終了。
  不正 SFZ（サンプル欠落）は exit 0 のまま無音 WAV を書き出した（クラッシュなし）。
- ただし CLAP はホストと同一プロセスで動くため、**プラグイン自体の segfault/abort は
  ホストプロセスを巻き込む**（今回の sfizz では再現せず）。製品では ADR-0002 の
  外部 Worker 方針に沿って、T6 のプラグインホストを**別プロセス隔離**する必要がある。

## Alternatives

- **libsfizz を Rust ワークスペースへ直結する**: オフライン用途は単純ですが、Linux の
  配布物は実行ファイル中心で `libsfizz` 開発パッケージが環境に無く、CMake/C++ ビルドと
  FFI（または別プロセスヘルパー）が必要です。ワークスペースの `unsafe_code = "forbid"`
  と衝突し、T4 の純 Rust エンジン／CLI を汚すため不採用（T6 以降も直結構成は別プロセス
  ヘルパーなしでは不可）。
- **CLAP ホストを同一プロセスで製品に組み込む**: 実装は容易ですが、プラグインの
  segfault/abort がホスト全体を巻き込むため不採用。T6 ではプロセス隔離した Worker 内で
  CLAP ホストを動かします。
- **T4 から SFZ 再生を製品 CLI に組み込む**: ライセンス・配布物・CMake/FFI の不確実性を
  T4 の純 Rust エンジンとゴールデン WAV 検証へ持ち込むため不採用。T4 はスパイク記録と
  純 Rust のオフラインレンダに限定します。

## Open Questions

- **残ブロッカー（Windows 実機）**: Windows 向け配布物（`sfizz_render.exe`、
  `sfizz-nightly-win64.exe`）の存在は確認しましたが、実機での sfizz/CLAP 実行は未検証です。
- **残ブロッカー（CLAP の固定版）**: 確認した `sfizz.clap` は nightly ビルドであり固定
  リリースではありません。T6 で固定バージョンと状態形式の互換性を確定する必要があります。
- **残ブロッカー（libsfizz 直結）**: `libsfizz` の固定版開発パッケージは環境の apt に
  無く、直結構成を採る場合は CMake 導入とソースビルドが前提です。
- VST3 SDK／ラッパー由来部分のライセンス条件は [ADR-0006](0006-licensing.md) の VST3
  方針に従い、T6 で別途確定します。
