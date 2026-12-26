# Kernel Sound Studio

> **コンセプト：最小の核（Kernel）に、自由な外づけを。**

カジュアルな音編集から、本格的なミキシング、楽譜作成・採譜までを、1つの「薄い Rust コア＋拡張」でシームレスに繋ぐオープンソース（OSS）の音楽制作ソフトです。

企画の背景・全体像は [`code_artifact.md`](code_artifact.md) を参照してください（本ドキュメント整備では変更しません）。

## 現在の位置づけ

- 本リポジトリは **T1：プロジェクトドキュメント／ADR 整備**、**T2：Rust ワークスペース＋GPUI/Wayland スパイク**、**T3：kss-core（メディアストア・時間/テンポ・ドキュメント・コマンド Undo）**、**T4：共通エンジン（kss-engine）＋ヘッドレスレンダ CLI（kss-cli）＋SFZ/CLAP スパイク** の成果物を含みます。SFZ/CLAP スパイク結果は [ADR-0007](docs/decisions/0007-audio-engine-sfz-clap.md) に、GPUI/Wayland スパイク結果は [ADR-0003](docs/decisions/0003-gpui-stack-wayland-no-webview.md) に記載します。さらに **T5：kss-app シェル（gpui-component DockArea）＋kss-container-api（コンテナ契約）＋kss-ui（トークン/プリミティブ）＋プロファイル（DAW/Score/Retro、遅延初期化）＋音声編集コンテナ（kss-audio-editor）**、**T6：DAW 拡張コンテナ（kss-container-daw）＋プラグインホスト（kss-plugin-host: CLAP 優先・プロセス隔離・状態保存/復元・クラッシュ復旧・レイテンシ/PDC）＋ビット低減 FX** を含みます。T6 の CI では外部プラグイン配布物に依存せず、同じワーカー境界で動く決定的な参照モックで検証します（VST3 は SDK ライセンス方針確定まで既定無効、実験モードでアダプタ差し替え可能）。さらに **T7：kss-score-model / kss-score-xml（スコアモデル・MusicXML入出力・再生イベント変換）**、**T8：kss-score-layout + kss-container-score（純Rustヘッドレスレイアウト、GPUIネイティブ譜面パネル、新規作成／音符編集／歌詞IME／再生カーソル／MusicXML入出力、Scoreプロファイル分離）** を含みます。また **T14：譜面編集UX（マウス選択・スクロール・小節追加）**、**T15：オーケストラ向けマルチパート譜面対応（パート追加/削除/名称・略称、パート別スタッフ、段組み/括弧/スペーシング、複数パートの MusicXML 往復と再生）** を実装しました。現状は最小縦切りMVP＋譜面編集/マルチパート拡張として動作し、記譜範囲と残課題は [docs/score-subset.md](docs/score-subset.md) に記載します。
- **T12：実ファイル I/O＋プロジェクト保存/読込**として、GPUI の OS ダイアログ（Wayland は portal、Windows はネイティブ）による WAV / MusicXML / プロジェクト（`.kssproj`、版付き JSON）の開く/保存を実装しました（一時ディレクトリ固定パスは廃止）。プロジェクトはドキュメント＋メディア参照（ハッシュ検証つき）＋譜面＋テンポ/トラック等を保持し、読込時は参照整合性を全検証してから差し替えるため、検証失敗時も現在の編集は保持されます。形式の詳細は [docs/project-format.md](docs/project-format.md) を参照してください。
- ロードマップは [docs/roadmap.md](docs/roadmap.md) を参照してください。
- **T13：実 SFZ 再生統合＋Retro ワークフロー**として、`sfizz_render` を外部プロセスワーカーとして呼ぶ決定的オフライン SFZ 合成を `kss-engine` に接続し、DAW のノート再生と Retro プロファイル（実体コンテナ: ピアノロール MIDI＋SFZ 音源＋ビット低減）から SFZ を設定・再生できるようにしました。`sfizz.clap` の実ロードは現行ワークスペースの制約により未統合で、判断と検証制約は [ADR-0008](docs/decisions/0008-sfz-playback-sfizz-render-worker.md) に記録しています。SFZ 未指定・ファイル不在・`sfizz_render` 不在はそれぞれ明示エラーになります。`KSS_SFIZZ_RENDER` または `PATH` に `sfizz_render` がある環境では実 SFZ の非無音レンダをテスト／スモークで検証し、無い環境では理由付きでスキップします。実 `sfizz.clap` の製品ワーカー検証・実機聴取は未検証の制約として残ります。

## 採用する方針（要点）

| 項目 | 決定 |
| :--- | :--- |
| コア／アプリ形態 | 薄い Rust コア＋単一 GPUI アプリ |
| 拡張コンテナ | コンパイル時組込。プロファイル（DAW / Score / Retro）は遅延初期化 |
| 実行時 UI プラグイン | 保留（将来の検討事項として保持） |
| 重処理 | 重処理のみ外部 Worker（別プロセス）へ逃がす |
| UI スタック | `gpui = "0.3.0"`＋`gpui-component = "1.1.0"`（Apache-2.0） |
| プラットフォーム | Linux / Windows。Linux の受け入れ・検証は Wayland 必須（Wayland を必須の受け入れ・検証環境とし、X11 は feature 対応可） |
| WebView | 不採用 |
| ライセンス | OSS |
| 譜面 | 一から作成＋MusicXML 記譜整形。レイアウトは純 Rust ヘッドレスで GPUI から分離 |
| 音楽フォント | Bravura 1.392（OFL = SIL Open Font License 1.1、本体を `assets/fonts/` に同梱し Score プロファイル起動時に登録。出典・ハッシュは [docs/score-subset.md §10](docs/score-subset.md)） |
| 外部エングレーバ | テスト用のみ（製品動作には組み込まない） |
| 互換性基準 | MuseScore 往復（MusicXML のインポート／エクスポート往復） |
| コアモデル | 非破壊メディア、時間／テンポモデル、コマンド方式 Undo |

詳細は [アーキテクチャ](docs/architecture.md) と各 ADR を参照してください。

## ビルド要件／開発環境

- Rust は **rustup** で管理します。リポジトリ直下の `rust-toolchain.toml` がツールチェーンを **1.101.0**（`rustfmt` / `clippy` コンポーネント付き）に固定しているため、rustup を導入した環境ではリポジトリ内で `cargo` を実行すれば固定版が使われます（未導入の場合は `rustup toolchain install` で導入されます）。システムパッケージの古い rustc（例: 1.85.1）を直接使うと、依存クレートの解決に失敗することがあります。
- Linux では、CI（[`.github/workflows/ci.yml`](.github/workflows/ci.yml)）と同じ開発パッケージが必要です。

  ```sh
  sudo apt-get update
  sudo apt-get install -y \
    libfontconfig1-dev \
    libwayland-dev \
    libxkbcommon-dev \
    libegl1-mesa-dev \
    libvulkan-dev \
    libasound2-dev
  ```

- Windows では、CI（`windows-latest`）と同じ標準の MSVC 環境でビルドできます。
- 実行例（リポジトリ直下で）:

  ```sh
  cargo fmt --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo test --workspace
  cargo build --workspace
  cargo run -p kss-app        # GUI 起動（Linux では Wayland セッションが必要）
  cargo run -p kss-app -- --profile score   # プロファイル指定（daw|score|retro、既定 daw）
  cargo run -p kss-app -- --smoke --profile daw   # ヘッドレス・スモーク（初期化/再生/トリム/Undo、起動時間とピークRSSを表示）
  cargo run -p kss-app -- --smoke --profile retro # Retro スモーク（MIDI/Undo/ビット低減/SFZ。実 sfizz_render が無ければ理由付きスキップ）
  cargo run -p kss-app -- --version   # 画面なしでバージョン表示のみ確認
  cargo run -p kss-cli -- render      # ヘッドレスレンダ（既定: 48kHz/2ch/1s の決定的テスト音）
  cargo run -p kss-cli -- render --input in.wav --output out.wav \
    --trim-start 100 --trim-length 500 --fade-in 50 --fade-out 50 --gain-db -6
  cargo run -p kss-cli -- sfz-render --sfz instrument.sfz --output sfz.wav  # 外部 sfizz_render 経由
  ```

- SFZ 再生には外部 `sfizz_render`（BSD-2-Clause、sfizz 配布物に同梱）が必要です。`KSS_SFIZZ_RENDER=/path/to/sfizz_render` で明示するか、`PATH` に通してください。無い場合は SFZ 再生時に明示エラーとなり、実 SFZ のテスト／スモークは理由を表示してスキップします。`sfizz.clap` の製品ワーカー統合は未実装です（[ADR-0008](docs/decisions/0008-sfz-playback-sfizz-render-worker.md)）。

- トラブルシュート: `fontconfig` の pkg-config が見つからない、`libxkbcommon.so` の開発用リンクが無い等の環境依存の問題が出た場合は、まず上記の開発パッケージを導入してください。どうしても導入できない環境向けの一時回避として、`RUST_FONTCONFIG_DLOPEN=1` の指定や、`LIBRARY_PATH`／リンカオプションによるローカルのライブラリパス追加などが使えますが、これは環境ごとの一時的な回避策であり、リポジトリの設定にはハードコードしません。

## ドキュメント

- [アーキテクチャ](docs/architecture.md)
- [ロードマップ（T1〜T8）](docs/roadmap.md)
- [初期記譜範囲（score-subset）](docs/score-subset.md)
- [ADR 一覧](docs/decisions/README.md)
  - [ADR-0001 薄い Rust コア＋単一 GPUI アプリ](docs/decisions/0001-thin-rust-core-single-gpui-app.md)
  - [ADR-0002 コンパイル時コンテナとプロファイル、外部 Worker](docs/decisions/0002-compile-time-container-profiles-external-worker.md)
  - [ADR-0003 GPUI スタック・Wayland 必須・WebView 不採用](docs/decisions/0003-gpui-stack-wayland-no-webview.md)
  - [ADR-0004 譜面を一から作成する／純 Rust ヘッドレスレイアウト](docs/decisions/0004-score-engraving-from-scratch.md)
  - [ADR-0005 非破壊メディア・時間／テンポ・コマンド Undo](docs/decisions/0005-non-destructive-media-time-tempo-command-undo.md)
  - [ADR-0006 ライセンス方針](docs/decisions/0006-licensing.md)
  - [ADR-0007 音声エンジンと SFZ/CLAP 統合（sfizz スパイク結果）](docs/decisions/0007-audio-engine-sfz-clap.md)
  - [ADR-0008 SFZ 再生統合（外部 sfizz_render ワーカー）と Retro ワークフロー](docs/decisions/0008-sfz-playback-sfizz-render-worker.md)
- [企画書（原文）](code_artifact.md)

## 対象読者

1. 手軽に音を切り貼りしたいライト層
2. 既存のプラグイン資産を活かして本格制作したいクリエイター
3. 耳コピ・採譜・解析をワークフローに組み込みたい演奏家・編曲者
4. 独自の編集 UI やツールを作りたい開発者
