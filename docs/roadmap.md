# ロードマップ（T1〜T8）

[README](../README.md) / [アーキテクチャ](architecture.md) / [初期記譜範囲](score-subset.md) / [ADR 一覧](decisions/README.md)

本書は現在のタスクグラフ T1〜T8 に完全一致させた計画です。各タスクの着手時に、受け入れ条件・検証方法を個別タスクとして確定します。

現状: T1〜T8 はすべて実装済み（done）です。さらに T14（譜面編集UX：マウス選択・スクロール・小節追加）と T15（オーケストラ向けマルチパート譜面対応）、T29・T32・T34・T37〜T43・T51・T52 など UI／VST3／配布／音MAD 関連タスクが実装済みです。成果物の概要は [README](../README.md) の「現在の位置づけ」、譜面の記譜範囲・マルチパート対応・残課題は [score-subset](score-subset.md)、音MAD は [mad-audio-spec](mad-audio-spec.md) を参照してください。

## 一覧

| ID | タイトル | 依存 | 状態 |
| :--- | :--- | :--- | :--- |
| T1 | ドキュメント/ADR整備 | なし | done |
| T2 | Rustワークスペース雛形＋CI＋GPUI/Wayland/gpui-componentスパイク | T1 | done |
| T3 | kss-core メディアストア/時間・テンポ/ドキュメント/コマンドUndo | T2 | done |
| T4 | 共通エンジン＋SFZ/CLAPスパイク＋ヘッドレスレンダCLI | T3 | done |
| T5 | kss-appシェル＋kss-uiトークン/プリミティブ＋コンテナ契約＋プロファイル(DAW/Score/Retro,遅延初期化)＋音声編集コンテナ | T2, T4 | done |
| T6 | DAW拡張コンテナ: ピアノロールMIDI編集＋VST3/CLAPプラグインホスト＋ビット低減FX | T4, T5 | done |
| T7 | 譜面データモデル＋MusicXMLサブセット入出力＋再生イベント変換 | T3, T4 | done |
| T8 | 譜面レイアウト/記譜整形エンジン(SMuFL/Bravura、純Rustヘッドレス)＋譜面コンテナ統合 | T5, T7 | done |
| T9〜T20 | 実ファイル I/O・プロジェクト保存（T12）、実 SFZ 再生（T13）、譜面編集UX／マルチパート（T14/T15）、記譜整形とCIオラクル（T20）、DAWタイムライン（T17）、リアルタイム音声/MIDI（T18）、SFZ CLAPワーカー（T19）等 | — | done |
| T21 | 譜面入力・パート編集UX | — | done |
| T22 | 配布・回帰検証・性能ベースライン | T21 | done |
| T29 | UI デザイン刷新（A Console / oxide-amber） | — | done |
| T31 | Refined Console v2 モックアップ＋仕様（design/ ローカル） | T29 | done |
| T32 | Refined Console v2（A Quiet Console / glacial-ink＋warm-tape）実装・検証 | T31 | done |
| T36 | VST3 ワーカー＋PluginHost（実 sfizz.vst3 統合・T38 で UI） | T22 | done |
| T37 | DAW＋Retro 統合（単一 DawState・DAW/Score 2 プロファイル・プロジェクト統合） | T36 | done |
| T38 | VST3 プラグインのアプリ/UI 統合・v2 永続化・視覚検証 | T37 | done |
| T51 | 音MAD 音声 MVP（Audio-only・WAV 組込＋任意 ffmpeg・決定論的 DSP・DAW パネル／永続化） | T37 | done |
| T52 | 音MAD 実装のドキュメント反映と手動チェックリスト更新 | T51 | done |

## 各タスクの要点

### T1 ドキュメント/ADR整備（依存なし）

- README.md、`docs/architecture.md`、`docs/roadmap.md`、`docs/score-subset.md`、ADR-0001〜0007 を整備する（ADR-0007 は T4 の SFZ/CLAP スパイクで追加され、ドキュメント群に含める）。
- `code_artifact.md` は不変とする。
- 記録事項: 薄い Rust コア＋単一 GPUI アプリ、コンパイル時組込コンテナ＋プロファイル（DAW/Score/Retro）遅延初期化、実行時 UI プラグイン保留、重処理のみ外部 Worker、`gpui=0.3.0`＋`gpui-component=1.1.0`（Apache-2.0）、Wayland 必須・WebView 不採用・Linux/Windows・OSS、譜面は一から作成＋MusicXML 記譜整形、純 Rust ヘッドレスレイアウト（GPUI から分離）、Bravura (OFL)、外部エングレーバはテスト用のみ、MuseScore 往復基準、非破壊メディア、時間/テンポ、コマンド Undo。ライセンス方針は [ADR-0006](decisions/0006-licensing.md)。

### T2 Rustワークスペース雛形＋CI＋GPUI/Wayland/gpui-componentスパイク（依存 T1）

- Rust ワークスペースの雛形と CI を置く。
- `gpui = "0.3.0"`＋`gpui-component = "1.1.0"`（Apache-2.0）で GPUI/Wayland/gpui-component のスパイクを行う（[ADR-0003](decisions/0003-gpui-stack-wayland-no-webview.md)）。
- GPUI 0.3.0 の Linux は Wayland が first-class で X11 feature も存在する。Wayland を必須の受け入れ・検証環境とし、X11 は feature 対応可だが必須検証対象は Wayland とする。`WAYLAND_DISPLAY` 設定時に接続不可でも自動で X11 フォールバックしない挙動は本タスクで確認して方針を定める。
- Windows でも起動を確認する。WebView は使わない。

### T3 kss-core メディアストア/時間・テンポ/ドキュメント/コマンドUndo（依存 T2）

- kss-core に、メディアストア、時間・テンポ、ドキュメント、コマンド Undo を実装する。
- 元音声を破壊せず、ハッシュ付き参照でメディアを管理する（非破壊メディア）。
- サンプル位置を正とし、テンポマップで拍・小節・秒へ双方向変換する（時間/テンポ、[ADR-0005](decisions/0005-non-destructive-media-time-tempo-command-undo.md)）。
- すべての編集をコマンド化し、Undo/Redo を成立させる（コマンド Undo）。

### T4 共通エンジン＋SFZ/CLAPスパイク＋ヘッドレスレンダCLI（依存 T3）

- 共通エンジンと SFZ/CLAP スパイクを行い、ヘッドレスレンダ CLI を実装する。
- CLI の対象: WAV trim/fade/gain/オフラインレンダ、MIDIイベント/テンポ/トランスポート、sfizz統合検証、ゴールデンWAV。
- sfizz・CLAP のライセンスはスパイク前に確認する（[ADR-0006](decisions/0006-licensing.md)）。スパイク結果と T6 への方針は [ADR-0007](decisions/0007-audio-engine-sfz-clap.md) を参照。

### T5 kss-appシェル＋kss-uiトークン/プリミティブ＋コンテナ契約＋プロファイル(DAW/Score/Retro,遅延初期化)＋音声編集コンテナ（依存 T2, T4）

- kss-app シェルと、kss-ui のトークン/プリミティブを実装する。UI は GPUI ネイティブ描画で完結する。
- コンテナ契約を定め、プロファイル（DAW/Score/Retro,遅延初期化）を遅延初期化で切り替える（[ADR-0002](decisions/0002-compile-time-container-profiles-external-worker.md)）。
- 音声編集コンテナを実装する。実行時 UI プラグインは保留、宣言的 UI スキーマは将来の拡張候補として保留とする（[ADR-0003](decisions/0003-gpui-stack-wayland-no-webview.md)）。

### T6 DAW拡張コンテナ: ピアノロールMIDI編集＋VST3/CLAPプラグインホスト＋ビット低減FX（依存 T4, T5）

- DAW 拡張コンテナとして、ピアノロールMIDI編集を実装する。
- VST3/CLAPプラグインホストを実装する（状態保存/復元、クラッシュ分離、PDC）。VST3 SDK のライセンス方針は [ADR-0006](decisions/0006-licensing.md) に従い T3/T6 で確認する。
- ビット低減FXを実装する。

### T7 譜面データモデル＋MusicXMLサブセット入出力＋再生イベント変換（依存 T3, T4）

- 譜面データモデルを実装し、MusicXMLサブセット入出力を行う（初期記譜範囲は [score-subset](score-subset.md)）。
- 譜面モデルを再生イベントへ変換する。
- MusicXML は記譜整形の対象として取り込み、自前モデルへ正規化する。MuseScore 往復は T8 のレイアウト/記譜整形と合わせて検証する。

### T8 譜面レイアウト/記譜整形エンジン(SMuFL/Bravura、純Rustヘッドレス)＋譜面コンテナ統合（依存 T5, T7）

- 譜面レイアウト/記譜整形エンジンを、SMuFL/Bravura、純Rustヘッドレスで実装する。GPUI から分離し、GPUI 層は描画のみを担う（[ADR-0004](decisions/0004-score-engraving-from-scratch.md)）。
- 譜面コンテナを統合し、Score プロファイル（遅延初期化、T5）から利用できるようにする。
- 外部エングレーバはテスト用のみとし、MuseScore 往復を基準に検証する。製品動作には組み込まない。

### T14 譜面編集UX（マウス選択・スクロール・小節追加）（実装済み）

- Canvas のマウス選択・横ドラッグ／←→移動、コピー／ペースト、スクロール・ズーム、複数ページ送り、再生カーソル追従、小節の追加・挿入・削除を実装しました（詳細は [score-subset §9](score-subset.md)）。

### T15 オーケストラ向けマルチパート譜面対応（実装済み）

- 3 パート以上のスコア作成／編集／表示／再生、パート追加・削除・名称／略称、パート別スタッフ、複数パートの段組み・括弧・スペーシング、複数パート MusicXML 往復、マルチパート再生イベントを実装しました（詳細・残課題は [score-subset §2 / §8 / §9](score-subset.md)）。

### T29 UI デザイン刷新（A Console / oxide-amber）（実装済み）

- `kss-ui` のトークン/プリミティブ/UI 書体同梱と起動時登録、`kss-app` の主要クローム/パネル/鍵盤/ミキサー/Score/Retro、Score Canvas のトークン追従を実装しました（詳細・残課題は [design-system](design-system.md)）。キーバインド・マニフェスト・スモーク手順は不変です。

### T32 Refined Console v2（A Quiet Console / glacial-ink＋warm-tape）（実装済み）

- Instrument Sans（OFL 1.1）を追加し IBM Plex Sans JP を和文フォールバック、JetBrains Mono を数値用に維持。旧表示書体は製品から廃止し、配布ライセンスを `OFL-InstrumentSans.txt` に更新しました。フォント・OFL の SHA-256 は [design-system](design-system.md) に記録します。
- `ThemeTokens` を glacial-ink Dark/Light＋warm-tape Retro へ更新し、角丸 4/8/14、寸法 60/288/164/28/44/40/172/24/32/28/44/104/64、focus/motion トークンを追加しました。DAW は無彩色波形＋選択 accent・静かなミキサー、画面鍵盤は C3/C4/C5 ラベルのみ、Score/Retro はコンパクト化とコントラスト改善を行いました。
- Dock/PanelSlot/コマンド/ショートカット/プロジェクト形式/オーディオ処理は不変です。残課題は [design-system §7](design-system.md) を参照してください。

### T37 DAW＋Retro 統合（単一状態・プロファイル・プロジェクト）（実装済み）

- `kss-container-daw::DawState` に 16 ステップパターン（選択ステップ、Undo/Redo、試聴、ライブスケジュール、SFZ、既定ビット低減 8bit/24kHz）を統合し、`kss-container-retro` を `RetroState = DawState` / `RetroContainer = DawContainer` の薄い後方互換エイリアスに整理しました（別状態・別コンテナ・循環依存なし）。
- `DAW_EDITOR_MANIFEST` に `daw-pattern`（パターン / SFZ）を追加し、プロファイル UI を **DAW / Score の 2 つ**に整理。`ProfileId::Retro` と `--profile retro` は `Daw` へ正規化される互換エイリアスとして統合 DAW ワークスペースを起動します。`RETRO_EDITOR` / `RETRO_EDITOR_MANIFEST` / `RETRO_PROFILE` も DAW 側のエイリアスです。
- プロジェクト v2 は `daw_document` + `daw_settings`（`pattern` / `selected_step` / `sfz_path` / `bit_reduction` / `plugins`）へ統合保存し、旧 `retro_document` / `retro_settings` を移行読込します。旧 v2 で DAW/Retro 両ドキュメントがある場合は DAW へ統合し Retro MIDI ノートを取り込みます（警告を返す）。T36 の VST3 レコード形式（`format: "vst3"`）は維持します。
- 詳細は [architecture §8.3](architecture.md#83-dawretro-統合t37) と [project-format](project-format.md) を参照してください。T38 の VST3 UI 統合は未着手です。

### T38 VST3 プラグイン UI 統合＋DAW/Retro 視覚検証（実装済み）

- DAW Inspector のプラグインラックに VST3 パス入力＋「VST3を読込」（`daw-load-vst3`）、プラグインカード（VST3/CLAP バッジ・名前・ID/パス・latency・保存状態 bytes）、パラメータ適用（キー＋値）、状態保存／復旧／最後を削除、参照 CLAP 挿入、SFZ 開く/解除を実装しました。空欄・不存在・worker 不在・ロード失敗は `error_card` で表示し既存編集を保持します。
- ShellState に `vst3_plugin_path` と `insert_vst3_plugin` / `set_last_plugin_parameter` / `remove_last_plugin`、コマンド `daw.insert_vst3_plugin` / `daw.remove_plugin` / `daw.set_last_plugin_parameter` を追加。`KSS_VST3_PLUGIN` で入力欄を初期化し、`KSS_VST3_AUTOLOAD=1` は撮影・検証用オプトインです。
- `process_audio_with_events` と再生チェーンが VST3 ワーカーへ接続し、DAW スモークで実 `sfizz.vst3` をロード→パラメータ `"0"=0.6`→状態保存→v2 往復→復元後非無音レンダを確認します（実測例: live peak 0.0314 / restored peak 0.3289、latency 0）。環境未設定時は理由付き SKIP。
- `project_file` に VST3 レコード往復・状態復元・非無音、UI パス検証（空欄/不存在/破損 Base64）テストを追加。`scripts/package.sh` は存在すれば `kss-vst3-worker` と `licenses/VST3-SDK-MIT.txt` を同梱します。
- 視覚検証: `design/app-shots2/app-daw-vst3.png`（VST3 ロード済み・プラグインパネル表示）と `app-{daw,score,retro}.png` を niri で取得。残課題は IPlugView GUI エディタ、パラメータ列挙/プリセット UI、OS ファイル選択、Windows/macOS ワーカー、他社 VST3 検証です。

### T41 VST3 UI 仕上げ（OS 選択・パラメータ/プログラム/プリセット・エディタ）（実装済み）

- OS パス選択（`.so` 正規化）、フィルタ付きパラメータ一覧（遅延表示・最大 48 件・−/＋/数値）、プログラムリスト選択＋読込、ユーザープリセットの保存/読込/削除（`KSS_PRESET_DIR`/XDG data、破損非上書き）、X11 エディタ開閉とライフサイクルクローズを実装しました（Wayland ネイティブは非対応、X11/XWayland 固定）。
- 詳細・残課題は [architecture §8.4](architecture.md) / [project-format §7](project-format.md) / [ADR-0011](decisions/0011-vst3-sdk-worker-license.md) を参照してください。

### T22 配布・回帰検証・性能ベースライン（実装済み）

- Linux tar.gz（任意で AppImage）＋ Windows ZIP の配布スクリプト（`scripts/package.sh`）と GitHub Actions（`release.yml`、タグ push または手動実行で成果物を生成／アップロードし、タグ時は GitHub Release へ添付）を追加しました。sfizz バイナリはコミットせずパッケージング時に取得できた場合のみ同梱し（BSD-2-Clause 表示付き）、取得できない場合は SKIP して継続します。`kss-clap-worker` は `native/clap-worker/build.sh`（g++ のみ）で都度ビルドします（[distribution](distribution.md)、[ADR-0010](decisions/0010-distribution-and-sfizz-bundling.md)）。
- ヘッドレス Wayland（Xvfb 上の weston x11-backend。headless-backend は `wl_seat` を提供せず GPUI が panic するため不使用。weston は wlr-screencopy 非対応で grim 不可のため撮影は X11 root を `import`）によるスクリーンショット回帰（`scripts/screenshot-wayland.sh`、ツール無し環境は理由付きスキップ）と、スモーク指標（`startup+smoke elapsed` / `peak_rss` / `latency`）の性能ベースライン＋退行チェック（`scripts/perf-baseline.sh`、閾値は緩め／レポート中心）を追加しました。手動検証項目は [manual-checklist](manual-checklist.md) にまとめました（[performance](performance.md)）。

### T51 音MAD 音声 MVP（Audio-only）（実装済み）

- `kss-mad` にヘッドレスモデル（スライス・8 パッド・16 ステップ・選択状態）、最大 128 件のスナップショット Undo/Redo、`daw_settings.mad`（v1）JSON 検証・変換、決定論的スライス／パターンレンダリングと原子的 PCM16 WAV 書出を実装しました。`kss-engine::mad_dsp` に線形補間リサンプラ／varispeed、固定 OLA（フレーム 1024・ホップ 256・Hann窓）、フェード→正規化→ゲイン、サイレンス検出、WAV 内蔵デコード＋任意 ffmpeg デコード（`KSS_FFMPEG` → PATH、非同梱・別プロセス）を追加しました。
- `kss-container-daw::mad` が非破壊 `MediaStore` と `DawState` に統合し、`kss-app::mad_ui` が DAW の Center タブ **音MAD**（`daw-mad`、`PanelKind::Mad`）を描画します。ツールバー、波形／スライス一覧／インスペクタ、8 パッド（click 試聴・Shift+click 割当）、16 ステップ＋ステップエディタ、Undo/Redo（`Ctrl+Z` / `Ctrl+Shift+Z`）、既存 live audition 経由の試聴、WAV 書出を提供します。動画・映像 UI は持ちません。
- プロジェクト v2 に `daw_settings.mad` を追加し、欠落／`null` の v2 設定は空の既定状態、v1 は現在の状態を保持、`retro_settings.mad` 互換、不正時の読込拒否と編集保持、旧 `daw_settings.pattern` との共存を実装しました。
- 詳細は [ADR-0012](decisions/0012-mad-audio-support.md) / [音MAD 音声 MVP 仕様](mad-audio-spec.md) / [architecture §8.6](architecture.md) / [project-format](project-format.md) を参照してください。デコード・自動スライス・合成・書出は同期 UI 処理で、背景ジョブ化・波形フェードハンドルのドラッグ・複数パターン等は残課題です。

### T52 音MAD 実装のドキュメント反映と手動チェックリスト更新（実装済み）

- T51 の実装に合わせて [ADR-0012](decisions/0012-mad-audio-support.md) を確定し（Audio-only、WAV 組込＋任意・非同梱 ffmpeg、対応形式、決定論的 varispeed＋固定 OLA、`daw_settings.mad` 永続化、制約）、[architecture §8.6](architecture.md)、[project-format](project-format.md) の `daw_settings.mad` スキーマ／互換読込、[design-system §5 / §7.3](design-system.md) の音MAD タブ、[manual-checklist](manual-checklist.md) の自動／手動確認（ffmpeg 不在エラー含む）を更新しました。README／ロードマップの概要も同期しています。

## マイルストーン対応（企画書フェーズとの関係）

`code_artifact.md` §6 の Phase 1〜4 は、現在のタスクグラフ T1〜T8 へ次のように読み替えます。

- Phase 1（最小コア＋縦切りプロトタイプ）→ T2（ワークスペース＋GPUI スパイク）、T3（kss-core）、T4（共通エンジン＋ヘッドレスレンダ CLI）
- Phase 2（拡張と編集基盤）→ T5（kss-app シェル＋kss-ui＋コンテナ契約＋プロファイル＋音声編集コンテナ）、T6（DAW 拡張コンテナ）※実行時 UI プラグインと宣言的 UI スキーマは保留（ADR-0002 / ADR-0003）
- Phase 3（譜面・MusicXML ワークフロー）→ T7（譜面データモデル＋MusicXML サブセット入出力＋再生イベント変換）、T8（レイアウト/記譜整形エンジン＋譜面コンテナ統合）※外部 Worker を伴う採譜ワークフローは現行 T1〜T8 には含まれません（ADR-0002 の方針として保持し、導入タスクで確定します）
- Phase 4（エコシステム整備）の残部 → 現行 T1〜T8 の範囲外です。配布・安定化は後続タスクで扱います（ライセンス一覧の整備方針は ADR-0006）
