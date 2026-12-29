# Kernel Sound Studio

> **コンセプト：最小の核（Kernel）に、自由な外づけを。**

カジュアルな音編集から、本格的なミキシング、楽譜作成・採譜までを、1つの「薄い Rust コア＋拡張」でシームレスに繋ぐオープンソース（OSS）の音楽制作ソフトです。

企画の背景・全体像は [`code_artifact.md`](code_artifact.md) を参照してください（本ドキュメント整備では変更しません）。

## 現在の位置づけ

- 本リポジトリは **T1：プロジェクトドキュメント／ADR 整備**、**T2：Rust ワークスペース＋GPUI/Wayland スパイク**、**T3：kss-core（メディアストア・時間/テンポ・ドキュメント・コマンド Undo）**、**T4：共通エンジン（kss-engine）＋ヘッドレスレンダ CLI（kss-cli）＋SFZ/CLAP スパイク** の成果物を含みます。SFZ/CLAP スパイク結果は [ADR-0007](docs/decisions/0007-audio-engine-sfz-clap.md) に、GPUI/Wayland スパイク結果は [ADR-0003](docs/decisions/0003-gpui-stack-wayland-no-webview.md) に記載します。さらに **T5：kss-app シェル（gpui-component DockArea）＋kss-container-api（コンテナ契約）＋kss-ui（トークン/プリミティブ）＋プロファイル（当初 DAW/Score/Retro、T37 で Retro を DAW に統合し現在は DAW/Score の 2 つ、遅延初期化）＋音声編集コンテナ（kss-audio-editor）**、**T6：DAW 拡張コンテナ（kss-container-daw）＋プラグインホスト（kss-plugin-host: CLAP 優先・プロセス隔離・状態保存/復元・クラッシュ復旧・レイテンシ/PDC）＋ビット低減 FX** を含みます。T6 の CI では外部プラグイン配布物に依存せず、同じワーカー境界で動く決定的な参照モックで検証します（T36 で実 VST3 ワーカー／`Vst3Policy::Enabled` を実装し、T38 でプラグインラック UI・パス読み込み・パラメータ・状態保存/復旧・v2 永続化まで統合済み）。さらに **T7：kss-score-model / kss-score-xml（スコアモデル・MusicXML入出力・再生イベント変換）**、**T8：kss-score-layout + kss-container-score（純Rustヘッドレスレイアウト、GPUIネイティブ譜面パネル、新規作成／音符編集／歌詞IME／再生カーソル／MusicXML入出力、Scoreプロファイル分離）** を含みます。また **T14：譜面編集UX（マウス選択・スクロール・小節追加）**、**T15：オーケストラ向けマルチパート譜面対応（パート追加/削除/名称・略称、パート別スタッフ、段組み/括弧/スペーシング、複数パートの MusicXML 往復と再生）** を実装しました。さらに **T21：譜面入力・パート編集UX（キーボード音符入力モードと画面パレットからの音符・休符・付点・タイ・スラー入力、パート名・略称の入力欄とパート並べ替え、複数音符選択・一括削除/コピー/ペースト/nudge、縦ドラッグによる音高変更、MusicXML 取込時の未対応要素警告表示）** を実装しました（[docs/score-subset.md](docs/score-subset.md) §11）。現状は最小縦切りMVP＋譜面編集/マルチパート拡張として動作し、記譜範囲と残課題は [docs/score-subset.md](docs/score-subset.md) に記載します。
- **T12：実ファイル I/O＋プロジェクト保存/読込**として、GPUI の OS ダイアログ（Wayland は portal、Windows はネイティブ）による WAV / MusicXML / プロジェクト（`.kssproj`、版付き JSON）の開く/保存を実装しました（一時ディレクトリ固定パスは廃止）。プロジェクトはドキュメント＋メディア参照（ハッシュ検証つき）＋譜面＋テンポ/トラック等を保持し、読込時は参照整合性を全検証してから差し替えるため、検証失敗時も現在の編集は保持されます。形式の詳細は [docs/project-format.md](docs/project-format.md) を参照してください。
- **T17：マルチトラック・タイムライン＋ミキサー**として、`kss-container-daw` にタイムライン状態（複数 WAV/メディアの配置・移動・トリム・分割・削除、トラック追加/削除/名前、音量/パン/ミュート/ソロ、マスターバス、オフライン・ミックス WAV 書き出し）を実装し、GPUI で DAW プロファイルの「タイムライン」（Center）と「ミキサー」（Inspector）として操作できるようにしました。kss-core の `Track` にゲイン/パン、`Document` にマスター音量を持ち（プロジェクト v2 JSON・v1 互換）、`SetTrackMix`/`SetMasterGain`/`MoveRegion`/`SplitRegion` はコマンド Undo/Redo 対象です。`kss-engine` のオフライン混合はトラック音量/パン/ミュート/ソロとマスターバスを反映します。分割時の境界外フェードはクリップされます。ドラッグによるトラック間移動・右端トリムはタイムライン Canvas で操作でき、再生位置は共有トランスポートに同期します。現在の残課題はドラッグ先の重なり自動回避、クロスフェード編集 UI、オートメーション UI、パン law（等電力）の選択肢などです。
- **T18：リアルタイム音声スレッド＋MIDI／画面鍵盤試聴**として、`kss-audio-output` にロックフリー制御キュー（事前確保リング）と固定ボイス試聴シンセ（アタック／リリースランプ付き）を追加し、画面鍵盤（DAW／Retro プロファイルの「画面鍵盤」パネル、MIDI 48〜72）と外部 MIDI 入力（`midir`、feature `midi-input`。kss-app では既定有効）からのノート ON/OFF とライブバス音量を、コールバック経路でロック・割当なしに即時反映できるようにしました。再生開始／停止／シーク／ループ／音源差し替えには短いフェード（ポンプ側ランプ＋ループ境界マイクロフェード＋コールバック側フェードイン）を適用し、DAW タイムライン／ミキサー・音声編集・Score 再生・Retro のすべてに接続しています（`KSS_AUDIO_OUTPUT=null` でも同じ経路で動作し、デバイス不在時は従来どおり Null フォールバック）。SFZ の完全リアルタイム発音は T19 とし、T18 の試聴は簡易シンセによる即時発音です（既存の SFZ オフライン経路は不変）。残課題は SFZ リアルタイム化（T19）、コンピュータキーボード演奏、鍵盤のオクターブ移動、実 MIDI デバイスでの接続確認、ループフェードがブロック境界を跨ぐ場合の部分適用などです。詳細は [docs/architecture.md](docs/architecture.md) §8.2 を参照してください。
- **T24：リアルタイム音声＋MIDI／画面鍵盤の検証確定**として、cpal 実機テスト（再生位置進行・再生中シーク／ループ／音源差し替えのフェード経路・MIDI バイト列→試聴・停止位置固定・エラー無し）と画面鍵盤→実機 cpal の結合テストを `#[ignore]` 付きで確定し、スモークは `KSS_AUDIO_OUTPUT=cpal` 明示時に Null フォールバックや `has_error` を失敗として扱うようにしました（未設定時は従来どおり Null 継続）。自動確認の範囲と手順は [manual-checklist](docs/manual-checklist.md) の T24 節にまとめ、聴感と物理 MIDI キーボードでの発音は手動項目として残します。
- **T25：実 SFZ CLAP ワーカー＋Retro パターンの検証確定**として、実 `sfizz.clap` × `kss-clap-worker` の非無音レンダ・状態保存→復元（初回と復元レンダの波形一致）・`sfizz_render` へのフォールバック・ワーカー異常終了/abort 時の隔離と明示エラー・不正 SFZ 後のホスト生存を自動テストで確定しました。Retro 16 ステップパターンの編集／Undo/Redo／プロジェクト v2 保存／CLAP 優先のパターン試聴（非無音）もテストとスモークで確認し、`KSS_SFIZZ_CLAP`／`KSS_CLAP_WORKER`／`KSS_SFIZZ_RENDER` を明示した検証実行では未解決や非 CLAP フォールバックを失敗として扱います。手順は [manual-checklist](docs/manual-checklist.md) の T25 節にまとめ、実機での聴感確認は手動項目として残します。
- **T26：譜面入力・パート編集UXの検証確定**として、キーボード音符入力モード／画面パレット、パート名・略称と並べ替え、複数選択の一括削除／コピー／ペースト／nudge・縦ドラッグ音高変更、MusicXML 取込警告表示を、`kss-container-score` の E2E、`kss-app` の Score プロファイル E2E、Score スモーク、Verovio オラクル、全ワークスペーステストで確定しました。Wayland 実機でのキー入力・Shift クリック・矩形／縦ドラッグ・OS IME は [manual-checklist](docs/manual-checklist.md) の T26 節／手動項目に残します。
- **T32：Refined Console v2（A Quiet Console / glacial-ink＋warm-tape retro）**として、T31 で承認した仕様どおりに UI を刷新しました。Instrument Sans（OFL、可変 400–600、SHA-256 記録）を追加し IBM Plex Sans JP を和文フォールバック、JetBrains Mono を数値用に維持、旧コンデンス表示書体は製品表示から廃止（TTF/OFL 削除、配布ライセンスは `OFL-InstrumentSans.txt`）。`ThemeTokens` は glacial-ink Dark/Light と warm-tape Retro、角丸 4/8/14、寸法 60/288/164/28/44/40/172/24/32/28/44/104/64、focus 2px・motion 120/200/300/450ms を実装。UI は 60px 統合トランスポート＋34px Instrument Sans タイムコード、無彩色波形＋選択 accent、静かなミキサー/インスペクタ、C3/C4/C5 ラベルの画面鍵盤、Retro/Score のコンパクト化を適用し、Dock/PanelSlot/コマンド/ショートカット/プロジェクト形式/オーディオ処理は不変です。詳細・フォント SHA-256・未実装の残課題は [docs/design-system.md](docs/design-system.md) を参照してください（`design/` はローカル・gitignored）。
- **T29（履歴）：UI デザイン刷新（A Console / oxide-amber）**として、T32 以前のトークン/プリミティブ/書体同梱と主要クロームを実装しました。v2 の内容・現行フォント・残課題は [docs/design-system.md](docs/design-system.md) を参照してください。`design/` はローカルのみ（gitignored）です。
- **T42：UI/Score 残課題＋VST3 Inspector 仕上げ**として、Score ファイルメニューの外側クリック/Esc 自動クローズ、Part モードの ↑/↓ パート選択＋スクロール追従、Score 入力ドック 2 行目のボタン affordance、DAW 波形の縦中央化・空 Piano Roll の空状態化、Score 再生カーソルの小節頭クレフ/拍子重なり回避、VST3 Inspector のパラメータ ellipsis・プログラム/プリセットの上部配置・カード padding/スクロールバー改善・OS 選択待機中の progress 表示、主要画面遷移の `with_animation` を実装しました。hover/press の即時切替など GPUI 制約の残課題は [docs/design-system.md §7](docs/design-system.md) に明記しています。
- **T41：VST3 UI 仕上げ（OS 選択・パラメータ/プログラム/プリセット・エディタ・polish）**として、プラグインラックのパス欄に **「参照...」OS 選択ボタン**を追加（バンドルまたは内部 `.so` を選択し、`.so` は祖先の `.vst3` バンドルへ正規化）。パス入力＋「VST3を読込」も併存し、キャンセル/不正パス/worker 不在は状態を壊さず error_card 表示します。VST3 ロード後は `list_parameters` から**フィルタ検索＋遅延表示（最大 48 件/208px スクロール）のパラメータ一覧**、選択パラメータの −/＋・数値入力（0.0〜1.0）＋適用、program change/bypass の「特殊」ボタン、`list_programs` による**プログラムリスト選択＋番号読込**（非対応プラグインは明示）、**ユーザープリセット**（`KSS_PRESET_DIR` または XDG data 配下の `presets.json` に状態 Base64 を保存／一覧から読込・削除／破損は明示エラー）、プラグインカードの**「エディタを開く／閉じる」**（X11/XWayland ウィンドウ、`$DISPLAY` 未設定は error_card）を実装しました。プロファイル切替・プラグイン削除・ウィンドウ終了時に開いているエディタを閉じます。**Wayland ネイティブの VST3 GUI は非対応（X11/XWayland 固定）**で、GPUI への GUI 埋め込み・Windows worker（macOS は対象外）・他社 VST3 検証は残課題です。詳細は [docs/decisions/0011-vst3-sdk-worker-license.md](docs/decisions/0011-vst3-sdk-worker-license.md) と [docs/architecture.md](docs/architecture.md) と [docs/manual-checklist.md](docs/manual-checklist.md) の T41 節を参照してください。
- **T38：VST3 プラグイン UI 統合＋DAW/Retro 視覚検証**として、DAW Inspector のプラグインラックに **VST3 パス入力＋「VST3を読込」**、プラグインカード（形式バッジ/名前/ID/レイテンシ/保存状態バイト数）、パラメータ適用（キー＋値）、状態保存/復旧/最後を削除、参照 CLAP 挿入・SFZ 操作を実装しました。コマンド `daw.insert_vst3_plugin` / `daw.remove_plugin` / `daw.set_last_plugin_parameter` も追加。`KSS_VST3_PLUGIN` が設定されていれば入力欄へ初期値を入れ、`KSS_VST3_AUTOLOAD=1` の検証・撮影時のみ起動時に実 VST3 をロードします（通常起動は手動操作）。プロジェクト v2 は VST3 ディスクリプタ（パス ID / 名前 / `format: "vst3"` / latency）＋状態バイト列を保存・復元し、実 `sfizz.vst3` の往復・状態復元・非無音処理をテストと DAW スモークで検証します（環境未設定時は理由付きスキップ）。詳細は [docs/architecture.md](docs/architecture.md) §8.2 と [docs/manual-checklist.md](docs/manual-checklist.md) の T38 節を参照してください。
- **T39：VST3ワーカー拡張（パラメータ/プログラム列挙・選択・複数バス・他社検証）**として、`kss-vst3-worker` と `kss-plugin-host` のプロトコル/APIを拡張しました。`LIST_PARAMS` / `GET_PARAM_STRING` / `LIST_PROGRAMS` / `SELECT_PROGRAM` / `SET_BYPASS` / `LIST_BUSES` を追加し、`PluginHost` に `list_parameters` / `parameter_string` / `list_programs` / `select_program` / `set_bypass` / `list_buses`、型として `PluginParameterInfo`（bypass/program change等のflagsヘルパ付き）/ `PluginProgramsInfo` / `PluginBusLayout` 等を追加・re-exportしました。プログラム選択はVST3のprogram changeパラメータ経由、バイパスは `kIsBypass` パラメータ経由で、未対応・範囲外は明示エラーです。複数出力バスは全バスを処理してモノ/ステレオへ合算する方針を明文化しました。実 `sfizz.vst3` で params=2625・program lists=16（各128）・bypass id=1000・出力1バス(2ch/stereo, arrangement 0x3)、他社VST3の `sforzando.vst3` で params=2593・program listなし(空)・bypass id=9000・出力1バス(stereo)を実測しました（sforzandoはSFZ未ロード既定で無音、`getParamNormalized` が非即時更新のため設定確認は保存状態差分で実施）。詳細は [docs/architecture.md](docs/architecture.md) §8.4 と [ADR-0011](docs/decisions/0011-vst3-sdk-worker-license.md) を参照してください。
- **T40：VST3 IPlugView GUIエディタのホスト対応**として、`kss-vst3-worker` に `OPEN_EDITOR (14)` / `CLOSE_EDITOR (15)` を追加し、`IEditController::createView(kEditor)` → `IPlugView::setFrame(IPlugFrame*)` → `attached(X11EmbedWindowID)` を X11トップレベルウィンドウ＋子XEmbed親ウィンドウで実装しました。`IPlugFrame::resizeView` と Linux `IRunLoop`（FD/タイマ）を実装し、X11イベントループは別スレッドで処理するため、エディタ表示中も `PROCESS`/`SET_PARAM`/`LIST_PARAMS`/`CLOSE_EDITOR` が動作します。`PluginHost` に `open_editor(&mut self, id) -> Result<u64>`（X11ウィンドウID返却）と `close_editor(&mut self, id) -> Result<()>` を追加し、失敗は `PluginError::EditorUnavailable`、参照モック等は明示エラーです。実 `sfizz.vst3` + `DISPLAY=:0` で window `0x800001`（タイトル `sfizz - KSS VST3 Editor`）と子ウィンドウ `sfizz` 936x975 を `xwininfo` で確認し、表示中の非無音処理（peak=0.271813 / rms=0.164552）・params=2625・SET_PARAM（`-7.2 dB`）、表示中クラッシュ後のウィンドウ消滅と自動復旧（recovery_count=1）、`close_editor` 後のウィンドウ消滅・プラグイン生存を検証しました。X11ヘッダ/ライブラリは `libx11-dev` または `KSS_X11_INCLUDE_DIR`/`KSS_X11_LIB_DIR` で指定し（CIのapt手順にも `libx11-dev` を追記）、`DISPLAY` が無い場合はエラー／テストは理由付きスキップです。対応は `X11EmbedWindowID` のみで、Waylandでは **XWayland 経由**、**ネイティブ Wayland 埋め込みは未対応**、オフスクリーン描画・画像取得・他社プラグインのエディタ検証・アプリ側 UI 統合は残課題です。詳細は [docs/architecture.md](docs/architecture.md) §8.5 と [ADR-0011](docs/decisions/0011-vst3-sdk-worker-license.md) を参照してください。
- **T37：DAW＋Retro 統合**として、16 ステップパターン・SFZ・ビット低減・MIDI 編集を単一の `kss-container-daw::DawState` / `DawContainer` に統合し、`kss-container-retro` を薄い後方互換エイリアスへ整理しました。UI プロファイルは **DAW / Score の 2 つ**になり、DAW に「パターン / SFZ」（`daw-pattern`）タブを追加、鍵盤は `daw-keyboard` に一本化しました。`--profile retro` は `Daw` へ正規化される互換エイリアスで、スモークログは `profile=daw requested=retro effective=daw` を表示します。統合既定はビット低減 **8 bit / 24 kHz ON**。プロジェクト v2 は `daw_document` + `daw_settings`（`pattern` / `selected_step` 含む）へ統合保存し、旧 `retro_document` / `retro_settings` の移行、両ドキュメントがある旧ファイルのノート統合マージに対応します。T36 の VST3 レコード形式（`format: "vst3"`）は維持し、T38 で UI 統合を行います。詳細は [docs/architecture.md](docs/architecture.md) §8.3 と [docs/project-format.md](docs/project-format.md) を参照してください。
- **T34：譜面作成 UI/UX 再設計**として、Score 上部を 48px 単一コマンドバー（新規 4/8/16・undo/redo・モード 入力/編集/パート・ファイル▾・表示）に集約しました。入力モードはキャンバス直下に音価/付点/休符/音名/タイ/スラー/歌詞入力を 2 行ドックとして表示し、編集モードは選択数に応じた文脈バー、パートモードは左 196px レールに一覧・追加削除・並べ替え・スタッフ・小節・名前/略称＋適用を整理、空譜面には非侵襲のキーヒントカードを表示します。既存の音符入力・パート編集・全ショートカット/コマンド/MusicXML/プロジェクト/IME は不変で、詳細と残課題は [docs/design-system.md](docs/design-system.md) を参照してください。
- **T43：配布・クロスプラットフォーム検証（VST3 worker同梱／Windowsビルド／AppImage）**として、Linux 配布物の実生成（`scripts/package.sh linux --appimage`）と展開検査を実施しました。`dist/kernel-sound-studio-0.1.0-linux-x86_64.tar.gz` には `kss-vst3-worker`、`kss-clap-worker`、`bin/sfizz_render`、`plugins/sfizz.clap`、`licenses/VST3-SDK-MIT.txt`、`licenses/CLAP-MIT.txt`、`licenses/sfizz-BSD-2-Clause.txt`、Bravura OFL と UI フォント OFL 3 本（IBMPlex / InstrumentSans / JetBrainsMono）が含まれ、全バイナリの `ldd` に欠落なし、抽出版 `--version`／スモーク成功、抽出版 `kss-vst3-worker` 単体で実 `sfizz.vst3` の非無音 PROCESS（peak=0.271813 / rms=0.164552）を確認しました。AppImage も `appimagetool` で実生成し、`--version` と外部パス環境変数なしのスモーク（同梱 `sfizz_render` / `sfizz.clap` を使用、VST3 は未指定でスキップ）が成功しました。Windows 向けには `native/vst3-worker/build-windows.ps1`（MSVC、固定 VST3 SDK取得、X11不要・音声ワーカーのみ、`OPEN_EDITOR` は未対応エラー）と `native/clap-worker/build-windows.ps1`（`LoadLibraryA` 対応）を追加し、`ci.yml` の `windows-latest` と `release.yml` に MSVC ビルド＋`--help` 確認／成果物同梱を追加しました。**ローカルの Linux 環境では Windows ビルド・Windows実機動作は未実行**であり、GitHub Actions の push 後検証と手動確認が残課題です。対象プラットフォームは Linux / Windows で **macOS は対象外**、VST3 GUIは X11/XWayland の `X11EmbedWindowID` のみ、AppImage の AppStream/実アイコン整備は未対応です。手順・実測・制約は [docs/distribution.md](docs/distribution.md)、手動確認は [docs/manual-checklist.md](docs/manual-checklist.md) を参照してください。
- **T27：配布・回帰検証・性能ベースラインの検証確定**として、Release ワークフロー（`workflow_dispatch`）で Linux tar.gz／Windows ZIP が生成・アップロードされ、両成果物の SHA-256 とアーカイブ内容（実行ファイル・`licenses/`、Linux は `kss-clap-worker`／sfizz バイナリ同梱）を確認しました。CI は全ジョブ（Linux/Windows の fmt／clippy／test、Wayland feature、ヘッドレス Wayland スクリーンショット、性能ベースライン）が成功し、Wayland スクリーンショット PNG（190603 bytes）の生成、性能ベースラインの `--mode check` 成功、全ワークスペーステスト（217 passed／0 failed／2 ignored）を確定しました。実機 Wayland／Windows／実オーディオの手動確認は [manual-checklist](docs/manual-checklist.md) の T27 節／手動項目に残します。
- **T51：音MAD 音声 MVP（Audio-only）**として、DAW の Center タブに **「音MAD」**（`daw-mad`）を追加しました。WAV は内蔵デコーダで取り込み（MP3 / FLAC / OGG / M4A は任意・非同梱の ffmpeg がある場合のみ）、非破壊 `MediaStore` の参照＋パラメータでスライス（ピッチ・決定論的 OLA タイムストレッチ・リバース・ゲイン・フェード・正規化）を編集し、サイレンス自動スライス、8 パッド、16 ステップパターン、Undo/Redo（最大 128 件）、既存 live audition 経路での試聴、ループ 1..=64 の PCM16 WAV 書出を利用できます。状態は新規 `kss-mad` クレート、DSP／デコードは `kss-engine::mad_dsp`、DAW 統合は `kss-container-daw::mad` が担い、プロジェクト v2 の `daw_settings.mad`（`version: 1`）に保存します。動画・映像 UI は持たず、ffmpeg は同梱・自動取得せず `KSS_FFMPEG` → PATH で解決し、不在時は WAV のみ動作して圧縮形式は明示エラーになります。詳細は [音MAD 音声 MVP 仕様](docs/mad-audio-spec.md) / [ADR-0012](docs/decisions/0012-mad-audio-support.md) / [アーキテクチャ §8.6](docs/architecture.md) を参照してください。
- **T52：音MAD 音声 MVP のドキュメント反映**として、T51 の実装（`kss-mad`・`kss-engine::mad_dsp`・`kss-container-daw::mad`・`kss-app::mad_ui`）に合わせて [ADR-0012](docs/decisions/0012-mad-audio-support.md)、[音MAD 音声 MVP 仕様](docs/mad-audio-spec.md)、[アーキテクチャ §8.6](docs/architecture.md)、[プロジェクト形式](docs/project-format.md)、[デザインシステム §5 / §7.3](docs/design-system.md)、[手動検証チェックリスト](docs/manual-checklist.md) を更新しました。Audio-only、WAV 内蔵＋任意・非同梱 ffmpeg、決定論的 DSP（線形補間 varispeed＋固定 OLA）、`daw_settings.mad` 永続化・互換読込、8 パッド／16 ステップ、WAV 書出、同期 UI 処理や未接続 UI などの制約を反映しています。
- ロードマップは [docs/roadmap.md](docs/roadmap.md) を参照してください。
- **T13：実 SFZ 再生統合＋Retro ワークフロー**として、`sfizz_render` を外部プロセスワーカーとして呼ぶ決定的オフライン SFZ 合成を `kss-engine` に接続し、DAW のノート再生と Retro プロファイル（実体コンテナ: ピアノロール MIDI＋SFZ 音源＋ビット低減）から SFZ を設定・再生できるようにしました。`sfizz.clap` の実ロードは現行ワークスペースの制約により未統合で、判断と検証制約は [ADR-0008](docs/decisions/0008-sfz-playback-sfizz-render-worker.md) に記録しています。SFZ 未指定・ファイル不在・`sfizz_render` 不在はそれぞれ明示エラーになります。`KSS_SFIZZ_RENDER` または `PATH` に `sfizz_render` がある環境では実 SFZ の非無音レンダをテスト／スモークで検証し、無い環境では理由付きでスキップします。実 `sfizz.clap` の製品ワーカー検証・実機聴取は未検証の制約として残ります。

## 採用する方針（要点）

| 項目 | 決定 |
| :--- | :--- |
| コア／アプリ形態 | 薄い Rust コア＋単一 GPUI アプリ |
| 拡張コンテナ | コンパイル時組込。プロファイルは **DAW（Retro 統合）/ Score** の 2 つを遅延初期化（`--profile retro` は DAW 互換エイリアス、既定ビット低減 8bit/24kHz ON） |
| 実行時 UI プラグイン | 保留（将来の検討事項として保持） |
| 重処理 | 重処理のみ外部 Worker（別プロセス）へ逃がす |
| UI スタック | `gpui = "0.3.0"`＋`gpui-component = "1.1.0"`（Apache-2.0） |
| プラットフォーム | Linux / Windows（**macOS は対象外**）。Linux の受け入れ・検証は Wayland 必須（Wayland を必須の受け入れ・検証環境とし、X11 は feature 対応可）。VST3 GUI エディタは X11/XWayland の `X11EmbedWindowID` のみ対応 |
| WebView | 不採用 |
| ライセンス | OSS |
| 譜面 | 一から作成＋MusicXML 記譜整形。レイアウトは純 Rust ヘッドレスで GPUI から分離 |
| 音楽フォント | Bravura 1.392（OFL = SIL Open Font License 1.1、本体を `assets/fonts/` に同梱し Score プロファイル起動時に登録。出典・ハッシュは [docs/score-subset.md §10](docs/score-subset.md)） |
| UI デザイン | Refined Console v2（A Quiet Console / glacial-ink＋warm-tape retro）。トークン/プリミティブは `kss-ui`、UI 書体は Instrument Sans / IBM Plex Sans JP（和文フォールバック）/ JetBrains Mono（OFL 1.1、`assets/fonts/` 同梱、全プロファイル登録。詳細は [docs/design-system.md](docs/design-system.md)） |
| 外部エングレーバ | テスト用のみ（製品動作には組み込まない） |
| 互換性基準 | MuseScore 往復（MusicXML のインポート／エクスポート往復） |
| コアモデル | 非破壊メディア、時間／テンポモデル、コマンド方式 Undo |
| 音MAD | Audio-only（動画・映像なし）。DAW の `daw-mad` タブ、WAV 内蔵＋任意・非同梱 ffmpeg（MP3/FLAC/OGG/M4A、`KSS_FFMPEG` → PATH）、決定論的 varispeed＋固定 OLA、`daw_settings.mad`（v1）永続化、8 パッド／16 ステップ、WAV 書出（詳細は [docs/mad-audio-spec.md](docs/mad-audio-spec.md) / [ADR-0012](docs/decisions/0012-mad-audio-support.md)） |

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
    libasound2-dev \
    libx11-dev
  ```

  VST3 ワーカーは `native/vst3-worker/build.sh`（VST3 SDK を固定 commit で取得、`-lX11` リンク）、
  CLAP ワーカーは `native/clap-worker/build.sh` でビルドします。X11 開発ヘッダが標準パスに
  無い場合は `KSS_X11_INCLUDE_DIR`/`KSS_X11_LIB_DIR` で指定できます。
- Windows では、CI（`windows-latest`）と同じ標準の MSVC 環境でビルドできます。ネイティブ
  ワーカーは `pwsh native/clap-worker/build-windows.ps1` と
  `pwsh native/vst3-worker/build-windows.ps1`（Developer PowerShell / MSVC）でビルドします
  （Windows の VST3 エディタは未対応、音声ワーカーのみ）。**macOS はプロジェクト対象外**です。
- 実行例（リポジトリ直下で）:

  ```sh
  cargo fmt --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo test --workspace
  cargo build --workspace
  cargo run -p kss-app        # GUI 起動（Linux では Wayland セッションが必要）
  cargo run -p kss-app -- --profile score   # プロファイル指定（既定 daw。retro は DAW 互換エイリアス）
  cargo run -p kss-app -- --smoke --profile daw   # ヘッドレス・スモーク（初期化/再生/トリム/Undo＋T17タイムライン2トラックmix→WAV再読込・分割/Undo、起動時間とピークRSSを表示）
  cargo run -p kss-app -- --smoke --profile retro # 互換エイリアスで統合 DAW スモーク（requested=retro effective=daw）
  cargo run -p kss-app -- --version   # 画面なしでバージョン表示のみ確認
  cargo run -p kss-cli -- render      # ヘッドレスレンダ（既定: 48kHz/2ch/1s の決定的テスト音）
  cargo run -p kss-cli -- render --input in.wav --output out.wav \
    --trim-start 100 --trim-length 500 --fade-in 50 --fade-out 50 --gain-db -6
  cargo run -p kss-cli -- sfz-render --sfz instrument.sfz --output sfz.wav  # 外部 sfizz_render 経由
  ```

- **T19：実 SFZ CLAP ワーカー統合＋Retro パターン/ライブ試聴**として、リポジトリ内 `native/clap-worker/` に小型外部 C++ CLAP ワーカー（`build.sh` で g++ のみ、cmake 不要。CLAP ヘッダは MIT で同梱・表示済み）を追加し、`sfizz.clap` を別プロセス（レンダごとの子プロセス）でロード・隔離実行する経路を `kss-engine` へ統合しました。状態保存→復元、プラグイン報告レイテンシ、クラッシュ時の明示エラー（ホストは巻き込まれない）を実装し、CLAP 経路が使えない場合は従来の `sfizz_render` へフォールバックします（[ADR-0009](docs/decisions/0009-sfz-clap-worker-and-retro-pattern.md)）。Retro には 16 ステップパターン（ON/OFF・音高・ベロシティ編集、Undo/Redo、ループ再生、プロジェクト v2 保存）と SFZ パターン試聴を追加しました。残課題は長寿命リアルタイム発音（ライブキュー投入は現状簡易シンセ発音で、SFZ 音はオフライン試聴で確認）、Windows/macOS ビルド、固定版 sfizz での状態互換検証です（Windows ビルドは T43 で CI 検証整備、macOS は対象外）。
- **T22：配布・回帰検証・性能ベースライン**として、`scripts/package.sh`（Linux tar.gz／任意で AppImage、Windows ZIP）と `.github/workflows/release.yml`（タグ push または手動実行で成果物を生成／アップロードし、タグ時は GitHub Release へ添付）を追加しました。sfizz バイナリ（`sfizz_render` / `sfizz.clap`）はリポジトリへコミットせず、パッケージング時に取得できた場合のみ BSD-2-Clause 表示付きで同梱し、取得できない場合は SKIP して継続します。`kss-clap-worker` は `native/clap-worker/build.sh`（g++ のみ）で都度ビルドします（Windows ビルドは未整備）。ヘッドレス Wayland スクリーンショット回帰（`scripts/screenshot-wayland.sh`、Xvfb＋weston x11-backend で起動し X11 root を `import` で撮影。weston は wlr-screencopy 非対応のため grim では撮影しない。ツール無し環境は理由付きスキップ）と性能ベースライン／退行チェック（`scripts/perf-baseline.sh`、スモークの `startup+smoke elapsed` / `peak_rss` / `latency` を活用、閾値は緩め／レポート中心）も追加しました。詳細は [docs/distribution.md](docs/distribution.md)、[docs/performance.md](docs/performance.md)、[ADR-0010](docs/decisions/0010-distribution-and-sfizz-bundling.md) を参照してください。
- SFZ 再生には外部 `sfizz_render`（BSD-2-Clause、sfizz 配布物に同梱）か、実 `sfizz.clap`＋`kss-clap-worker` が必要です。CLAP 経路は `KSS_SFIZZ_CLAP=/path/to/sfizz.clap` と `KSS_CLAP_WORKER=/path/to/kss-clap-worker`（`native/clap-worker/build.sh` でビルド）で明示するか、実行ファイル隣/`plugins/` の標準配置を探します。`sfizz_render` は `KSS_SFIZZ_RENDER` または `PATH` から探します。どちらも無い場合は SFZ 再生時に明示エラーとなり、実 SFZ のテスト／スモークは理由を表示してスキップします。
- 音MAD の WAV 取込・編集・試聴・WAV 書出は外部ツール不要です。MP3 / FLAC / OGG / M4A は任意の外部 ffmpeg を `KSS_FFMPEG` → `PATH` の順で利用し、リポジトリや配布物には同梱しません。`KSS_FFMPEG` が不正な場合は `PATH` にフォールバックせず明示エラーになります（詳細は [docs/mad-audio-spec.md](docs/mad-audio-spec.md) §9）。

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
  - [ADR-0009 実 SFZ CLAP ワーカー統合と Retro ステップパターン](docs/decisions/0009-sfz-clap-worker-and-retro-pattern.md)
- [ADR-0010 配布形態と sfizz 同梱方針](docs/decisions/0010-distribution-and-sfizz-bundling.md)
- [ADR-0012 音MAD 音声 MVP の採用手法](docs/decisions/0012-mad-audio-support.md)
- [音MAD 音声 MVP 仕様（Audio-only）](docs/mad-audio-spec.md)
- [配布（distribution）](docs/distribution.md)
- [パフォーマンスベースライン（performance）](docs/performance.md)
- [デザインシステム（Refined Console v2 / A Quiet Console）](docs/design-system.md)
- [手動検証チェックリスト（manual-checklist）](docs/manual-checklist.md)
- [企画書（原文）](code_artifact.md)

## 対象読者

1. 手軽に音を切り貼りしたいライト層
2. 既存のプラグイン資産を活かして本格制作したいクリエイター
3. 耳コピ・採譜・解析をワークフローに組み込みたい演奏家・編曲者
4. 独自の編集 UI やツールを作りたい開発者
