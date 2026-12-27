# kss-clap-worker (native)

Linux x86-64 向けの小型外部 C++ CLAP ワーカー。`sfizz.clap` を別プロセスで
ロードし、MIDI ノートイベント列をオフライン合成して WAV を出力する。
Rust ホスト (`kss-engine::sfz::SfzClapRenderer`) はこの実行ファイルを
子プロセスとして起動するため、プラグインのクラッシュ/abort が
ホスト（GUI/エンジン）を巻き込まない。

## ビルド（再現手順）

要件: `g++`（C++17、Debian 14 で検証） + `libdl`。cmake は不要。

```sh
native/clap-worker/build.sh            # -> native/clap-worker/kss-clap-worker
# または
make -C native/clap-worker
```

配布時は実行ファイル隣に配置すること（探索順は下記）。
Windows 用ビルドは `build-windows.ps1`（MSVC、`LoadLibraryA`/`GetProcAddress`）を追加し CI 検証前提（ローカル Linux では未実行）。macOS は対象外。

```powershell
# Developer PowerShell for Visual Studio（または ilammy/msvc-dev-cmd 後）
pwsh native/clap-worker/build-windows.ps1   # -> native/clap-worker/kss-clap-worker.exe
```

## 使い方

```
kss-clap-worker <plugin.clap> <instrument.sfz> <out.wav> <sample_rate> <frames> \
                <events.txt|-> [state_in.bin|-] [state_out.bin|-]
```

- `events.txt`: 各行 `<frame> on <note> <velocity_1_127>` / `<frame> off <note> 0`
- `state_in.bin`: 前回の `state_out.bin` を渡すと状態を復元する。`-` の場合は
  sfizz CLAP 状態形式 v6 の既定状態を SFZ パスから合成する（sfizz 固有）。
- 標準出力: `latency_samples=<n>` / `peak=.. rms=..` /
  `state_load=..` / `state_save=true bytes=<n>`
- 環境変数 `KSS_CLAP_WORKER_CRASH=1` で意図的に `abort()` する（隔離テスト用）。

## パス探索（Rust 側）

- ワーカー: `KSS_CLAP_WORKER` → 実行ファイル隣の `kss-clap-worker` →
  カレントの `native/clap-worker/kss-clap-worker`
- プラグイン: `KSS_SFIZZ_CLAP` → 実行ファイル隣 / `plugins/` 配下の `sfizz.clap`
  → カレントの `sfizz.clap` / `plugins/sfizz.clap`

## ライセンス

- 本ワーカーのソース: このリポジトリのライセンスに従う（`../../LICENSE`、
  ルート `Cargo.toml` の `license` を参照）。
- CLAP ヘッダ (`vendor/clap/`): CLAP プロジェクト、MIT License
  （`vendor/CLAP-LICENSE.txt` 参照、Copyright (c) 2021 Alexandre BIQUE）。
- 対象プラグイン `sfizz.clap` 自体は同梱しない。利用者は sfizz (BSD-2-Clause)
  の配布物から取得し、`KSS_SFIZZ_CLAP` 等で指すこと。配布時の表示義務は
  ADR-0009 を参照。
