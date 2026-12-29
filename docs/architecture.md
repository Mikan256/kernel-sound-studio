# アーキテクチャ

[README](../README.md) / [ロードマップ](roadmap.md) / [初期記譜範囲](score-subset.md) / [ADR 一覧](decisions/README.md)

## 1. 全体像

Kernel Sound Studio は **薄い Rust コア＋単一 GPUI アプリ** です。
コアはデータと時間の真実のみを保持し、編集・DSP・推論などの重い処理や拡張は外づけにします。

- 決定の根拠: [ADR-0001](decisions/0001-thin-rust-core-single-gpui-app.md)
- 企画原文: [`code_artifact.md`](../code_artifact.md)（不変）

```text
┌──────────────────────────────────────────────────────────────┐
│ 単一 GPUI アプリ（gpui 0.3.0 + gpui-component 1.1.0）          │
│  シェル / ドッキング / トランスポート / ビュー・スロット       │
│  プロファイル: DAW（Retro統合）/ Score（遅延初期化）           │
├──────────────────────────────────────────────────────────────┤
│ 薄い Rust コア                                                │
│  非破壊メディアストア │ 時間/テンポモデル │ コマンド/Undo     │
│  ドキュメントモデル   │ 実行オーケストレータ（ジョブ窓口）     │
├──────────────────────────────────────────────────────────────┤
│ 純 Rust ヘッドレス譜面レイアウト（GPUI から分離）             │
│  MusicXML 記譜整形 │ Bravura (OFL) 用グリフ配置               │
├──────────────────────────────────────────────────────────────┤
│ 外部 Worker（別プロセス）※重処理のみ                          │
│  採譜・重い解析・AI 推論・書き出しなど                         │
└──────────────────────────────────────────────────────────────┘
```

## 2. 薄い Rust コア（残す責務）

コアに残すのは以下の 4 責務のみです。根拠: [ADR-0001](decisions/0001-thin-rust-core-single-gpui-app.md)、[ADR-0005](decisions/0005-non-destructive-media-time-tempo-command-undo.md)。

1. **非破壊メディアストア** — 元音声・録音テイク・ハッシュ管理。上書き破壊しない。
2. **時間/テンポモデル** — サンプル位置と拍・小節・秒の双方向変換、テンポマップ、PDC（プラグイン遅延補正）の基準値。
3. **統一ドキュメントモデル** — トラック／リージョン／クリップ／マーカー／オートメーション／譜面の ID と版管理。コマンド方式 Undo/Redo の真実。
4. **実行オーケストレータ** — リアルタイム音声グラフの実行窓口と、非同期ジョブ（採譜・書き出し・解析）のキュー窓口。

### 2.1 非破壊メディア、時間/テンポ、コマンド Undo

- オリジナルメディアは不変。トリム・フェード・配置は参照とパラメータで表現する（非破壊）。
- 時間はサンプル位置を正とし、テンポマップ経由で拍・小節・秒へ変換する（時間/テンポを分離して保持）。
- 編集操作はすべてコマンドとして実行し、Undo/Redo はコマンド履歴で再現可能にする。状態の直接書き換えを拡張から行わせない。

## 3. コンテナ／プロファイル／拡張の境界

根拠: [ADR-0002](decisions/0002-compile-time-container-profiles-external-worker.md)

| 仕組み | 方式 | 備考 |
| :--- | :--- | :--- |
| コンテナ | コンパイル時組込 | 拡張コンテナをビルド時に組み込む。実行時の動的 UI ロードはしない |
| プロファイル | DAW（Retro 統合）/ Score を遅延初期化 | 起動時は最小構成のみ初期化し、選択されたプロファイルを遅延初期化する。`retro` は後方互換エイリアスとして DAW に正規化する |
| 実行時 UI プラグイン | 保留 | 現時点では採用しない。将来の検討事項として保持する |
| 重処理 | 重処理のみ外部 Worker | 採譜・重い解析・AI 推論などは別プロセス Worker。UI スレッド／リアルタイムスレッドでは実行しない |
| 軽い編集・制御 | コア内コマンド／コンパイル時組込拡張 | UI は GPUI ネイティブ描画で完結。宣言的 UI スキーマは将来の拡張候補として保留 |

「実行時 UI プラグイン保留」は、企画書にあった実行時プラグインホストの構想を否定するものではなく、現段階の MVP ではリスクと複雑性を避けて先送りする決定です。

## 4. UI スタック

根拠: [ADR-0003](decisions/0003-gpui-stack-wayland-no-webview.md)

- `gpui = "0.3.0"`＋`gpui-component = "1.1.0"`（Apache-2.0）
- Linux / Windows を対象とし、Linux では **Wayland を必須の受け入れ・検証環境** とします。GPUI 0.3.0 の Linux は Wayland が first-class で X11 feature も存在しますが、X11 は feature 対応可とし、必須検証対象は Wayland です。`WAYLAND_DISPLAY` 設定時に接続不可でも自動で X11 フォールバックしない挙動は T2 で確認して方針を定めます。
- **WebView 不採用**（UI は GPUI ネイティブ描画で完結。宣言的 UI スキーマは将来の拡張候補として保留）
- 本体は OSS として公開する

本体シェルが担う機能:

- ドッキング／ワークスペース枠、タブ、プロファイル切替
- 共通トランスポート＆ルーラ（再生位置、ループ範囲、テンポ/拍表示、選択区間）
- ビュー・スロット（メインキャンバス、インスペクタ、ボトムドック、ジョブ進捗）
- コマンド／選択バス（選択中クリップ・ノート・区間を拡張で共有）

## 5. 譜面（Score）

根拠: [ADR-0004](decisions/0004-score-engraving-from-scratch.md)、範囲: [score-subset](score-subset.md)

- 譜面は外部エングレーバへの依存ではなく **一から作成** する。
- MusicXML を取り込み、**MusicXML 記譜整形**（記譜上の整形・正規化）を行って自前のモデルへ写す。
- レイアウトは **純 Rust ヘッドレス** とし、GPUI から分離する。GPUI 層はレイアウト結果のグリフ配置を描くだけに徹する。これによりレイアウト単体をテスト可能にする。
- 音楽フォントは **Bravura（OFL）** を使用する。
- 外部エングレーバは **テスト用のみ**（例: MuseScore による往復検証の基準データ生成）。製品動作には組み込まない。
- 互換性の基準は **MuseScore 往復**: MusicXML インポート→自前モデル→エクスポート→MuseScore で再インポート、を合格条件とする。
- 検証確定（T26）: キーボード音符入力・画面パレット、パート名／略称・並べ替え、複数選択の一括編集・縦ドラッグ、MusicXML 取込警告を、headless 状態 E2E（`kss-container-score`）、シェル E2E（`kss-app` の Score プロファイル）、Score スモーク、Verovio オラクル、全ワークスペーステストで確定します。Wayland 実機でのキー入力・Shift クリック・矩形／縦ドラッグ・OS IME は [手動検証チェックリスト](manual-checklist.md) の T26 節／手動項目として残します。

## 6. データの流れ（例）

```text
音声ファイル ──► 非破壊メディアストア（ハッシュ付き参照）
                      │
テンポマップ ──► 時間/テンポモデル ──► ドキュメントモデル ──► コマンド/Undo 履歴
                      │                      │
                      │                      ├─► DAW プロファイル（遅延初期化）
                      │                      ├─► DAW プロファイル（Retro パターン/SFZ を統合）
                      │                      ├─► Score プロファイル（遅延初期化）
                      │                      │     └─ 純 Rust ヘッドレスレイアウト ─► GPUI 描画
                      │
重い解析ジョブ ──► 外部 Worker ──► 候補 MIDI / MusicXML / 記譜案 ──► レビュー ──► 確定
```

採譜結果の再生成で手修正が消えないよう、`Base（解析案）` と `Override（手修正）` を分離保持し、承認分のみ確定レイヤへ昇格する方針は企画書（`code_artifact.md` §5）を引き継ぎます。

## 7. プラットフォームと制約

- Linux（Wayland を必須の受け入れ・検証環境とし、X11 は feature 対応可）/ Windows
- WebView 不採用のため、Web 技術に依存するビューは想定しない
- リアルタイム音声スレッドではロックフリー／無割り当てを基本とし、GUI 操作を直接行わない

## 8. 音声エンジンとプラグインホスト

根拠: [ADR-0007](decisions/0007-audio-engine-sfz-clap.md)、[ADR-0002](decisions/0002-compile-time-container-profiles-external-worker.md)、[ADR-0008](decisions/0008-sfz-playback-sfizz-render-worker.md)、[ADR-0009](decisions/0009-sfz-clap-worker-and-retro-pattern.md)、[ADR-0011](decisions/0011-vst3-sdk-worker-license.md)

- 共通エンジン（`kss-engine`）は GPUI 非依存のヘッドレス実装とし、WAV 入出力、非破壊トリム／フェード／ゲイン、決定論的オフラインレンダ、MIDI イベント／テンポ変換、サンプル正確なトランスポートを担います。ヘッドレスレンダ CLI（`kss-cli`）がその実行経路です。
- SFZ 再生は T13 で **外部 `sfizz_render` を別プロセスワーカーとする決定的オフライン SFZ 合成** をエンジンへ接続しました（[ADR-0008](decisions/0008-sfz-playback-sfizz-render-worker.md)）。T19 で **実 `sfizz.clap` を外部 C++ ワーカー（`native/clap-worker/kss-clap-worker`、g++ のみでビルド可能、CLAP ヘッダ MIT 同梱）で別プロセスロードする経路** を追加し（[ADR-0009](decisions/0009-sfz-clap-worker-and-retro-pattern.md)）、統一レンダ `render_sfz_offline_ex` が CLAP を優先して `sfizz_render` へフォールバックします。ワーカーはレンダごとに子プロセス起動され、状態保存→復元・レイテンシ報告・クラッシュ時の明示エラーを担います。パス探索は `KSS_SFIZZ_CLAP`/`KSS_CLAP_WORKER` → 実行ファイル隣/`plugins/` です。`libsfizz` は Rust ワークスペースへ直結しません（ADR-0007）。
- ステップパターン（16 ステップ、ON/OFF・音高・ベロシティ・選択ステップ、スナップショット Undo/Redo、ループ変換、ライブスケジュール変換）は T37 で `kss-container-daw::pattern` に移設し、単一の `DawState` が保持します。`kss-container-retro` は `RetroState = DawState` / `RetroContainer = DawContainer` の薄い再エクスポート・互換エイリアスで、別状態・別コンテナ・循環依存を持ちません（`kss-container-retro::pattern` も再エクスポート）。旧 `retro.*` コマンドは統合 DAW 状態の互換エイリアスで、`daw.pattern_*` コマンドも同じ状態を操作します。試聴は SFZ オフライン描画（CLAP 優先）で音を確認し、ライブ試聴キューへは簡易シンセ発音を投入します。パターンはプロジェクト v2 の `daw_settings.pattern` に保存します（旧 `retro_settings.pattern` は互換読込）。
- 検証確定（T25）: 実 `sfizz.clap` × `kss-clap-worker` の非無音レンダ・状態保存→復元（復元波形が初回と一致）・ワーカー異常終了/abort の隔離と明示エラー・`sfizz_render` フォールバック・不正 SFZ 後のホスト生存を自動テストで確定します。Retro 16 ステップパターンは編集・Undo/Redo・v2 永続化・CLAP 優先の非無音試聴までテストとスモークで確認します。`KSS_SFIZZ_CLAP`/`KSS_CLAP_WORKER`/`KSS_SFIZZ_RENDER` を明示した検証実行では、未解決や非 CLAP フォールバックを SKIP／成功として握り潰さず失敗にします。実機での聴感確認は [手動検証チェックリスト](manual-checklist.md) の T25 節／手動項目に残します。
- プラグインホスト（`kss-plugin-host`）は CLAP 優先・プロセス隔離を基本とし、状態保存／復元、クラッシュ復旧、レイテンシ／PDC を担います。T36（[ADR-0011](decisions/0011-vst3-sdk-worker-license.md)）で **VST3 実装を統合**しました: `PluginFormat::Vst3` のパス形式 ID は外部 C++ ワーカー `native/vst3-worker/kss-vst3-worker`（`KSS_VST3_WORKER` → 実行ファイル隣接 → `native/vst3-worker/` → `plugins/`）で別プロセスロードします。ワーカーは既存 framed protocol（LOAD/PROCESS/SAVE_STATE/LOAD_STATE/SET_PARAM/SIMULATE_CRASH/SHUTDOWN）を実装し、状態保存／復元・レイテンシ報告・クラッシュ時の明示エラーを担います。`Vst3Policy` は既定 `Enabled`、`Disabled` で明示拒否でき、旧称 `EnabledExperimental` を互換維持します。CLAP／参照モック用 `kss-plugin-worker`（`KSS_PLUGIN_WORKER`）または in-process モックと形式別に共存し、非パス ID の参照モック（`mock.vst3.gain` 等）は従来経路を維持します。VST3 SDK はリポジトリへ同梱せず `native/vst3-worker/build.sh` が固定 commit で取得し、実測ライセンスは MIT（写しを同梱）です。検証は実 `sfizz.vst3` の非無音発音・状態復元・クラッシュ隔離まで行い、環境依存が無い場合は理由付きスキップします。T37 で DAW 状態・プロジェクト・ワークスペースへの統合を完了し、VST3 プラグインの GUI エディタ／アプリ UI 統合（T38）は残課題です。

### 8.1 DAW マルチトラック・タイムライン＋ミキサー（T17）

- ヘッドレス状態は `kss-container-daw::timeline`（`DawState` 拡張）が持ち、GPUI 層（`kss-app::ui` の `DawTimelinePanel`／`DawMixerPanel`）は描画とポインタ操作だけを担います。矩形写像（`layout_timeline`）もヘッドレス側に置き、単体テスト可能にします。
- 真実は `kss-core` の `Track`／`Clip`／`Region`／`Document` です。配置・移動（トラック間含む）・トリム（オフセット／長さ・右端ドラッグ）・分割・削除、トラック追加／削除／名前、音量（`gain_db`）／パン／ミュート／ソロ、マスターバス（`Document::master_gain_db`）はすべてコマンド経由で Undo/Redo 対象にします（`SetTrackMix`／`SetMasterGain`／`MoveRegion`／`SplitRegion` 等）。WAV／メディア取り込みは非破壊で、検証（形式・サンプルレート・チャンネル数・空でないこと）を失敗時は状態を変えずに行います。
- オフライン・ミックス（`mix_buffer`／`mix_wav_bytes`／`export_mix_wav_file`）はエンジンの決定論的レンダに委ね、ミュート／ソロ・音量／パン・マスターを反映します。再生位置は共有トランスポートと同期し、プロジェクト保存（v2 JSON、v1 互換の既定値読込）へトラック mix とマスターが含まれます。
- 残課題: ドラッグ先の重なり自動回避、クロスフェード編集 UI、オートメーション UI、パン law（等電力等）の選択肢、フェードのハンドル編集。ドラッグ移動・末尾トリム・ボタン経由の分割／トリム／削除は実装済みです。

### 8.2 リアルタイム音声スレッド＋試聴（T18）

- スレッド構成は従来どおり「UI → mpsc コマンド → ポンプスレッド（ブロックレンダ）→ SPSC リング → cpal コールバック（読むだけ）」です。T18 で追加したのは、UI／MIDI スレッドからポンプ側の試聴シンセへノートとパラメータを届けるロックフリー制御キュー（`kss-audio-output::live::ControlQueue`、事前確保の `AtomicU64` リング、CAS 予約＋原子的ストア、満杯時はドロップして詰まらせない）です。cpal コールバックはこのキューにも触らず、ロック・ヒープ割当なしの根拠は「コールバックは事前確保リングの読出しと、固定状態のフェード計算のみ」です。ポンプ側の試聴シンセも固定長ボイス配列で割当を行いません。
- 試聴経路: すべての実時間音源は `ShellState::push_output_source` で `LiveAuditionSource` にラップされ、内側のタイムライン／音声編集／Score／Retro 再生へ、画面鍵盤（統合 DAW の「画面鍵盤」パネル）と外部 MIDI 入力（`midir`、feature `midi-input`）のノートを重ねます。イベント適用とゲインランプはフレーム単位のためブロック分割に依存しません。MIDI 入力はデバイス不在・機能無効・`KSS_MIDI_INPUT=off` でも起動を継続し、状態ラベルだけを残します。試聴シンセは簡易正弦波です。T19 で SFZ 音そのものは CLAP ワーカー優先のオフライン描画経路（§8）から到達できるようになりましたが、ライブキューへの投入は簡易シンセ発音であり、SFZ の完全リアルタイム発音（長寿命ワーカー）は残課題です。
- クリック抑制: ポンプ側 `Fader`（再生開始 512 フレームのフェードイン、停止・シーク・差し替え前の 512 フレームのフェードアウト後に遷移を実行）、ループ境界前後のマイクロフェード（64 フレーム）、およびリングフラッシュ世代番号を検知するコールバック側フェードイン（128 フレーム）を組み合わせます。シーク・差し替え時は即時性を優先してリングをフラッシュし、両側のフェードインで不連続を抑えます。停止時はフラッシュせずフェードアウト末尾をリングに残します。`KSS_AUDIO_OUTPUT=null` でも同じポンプ／フェード経路を通ります。
- 検証確定（T24）: cpal 実機テスト（再生位置進行・再生中シーク／ループ／音源差し替えの各フェード経路・MIDI バイト列→ライブ試聴・停止位置固定・`has_error` 無し）、画面鍵盤→実機 cpal の結合テスト、および `KSS_AUDIO_OUTPUT=cpal` 明示時のスモーク全プロファイル（Null フォールバック時は失敗、`has_error` 時も失敗）で確定します。自動確認はコールバック消費とエラー無しまでであり、聴感（音が聞こえること・クリック音の有無）と物理 MIDI キーボードでの発音は [手動検証チェックリスト](manual-checklist.md) の手動項目として残ります。
- 残課題: SFZ の完全リアルタイム化（長寿命 CLAP ワーカー。通常のノード再生/パターン試聴は CLAP 優先オフライン描画で到達）、コンピュータキーボードからの演奏（現状は画面鍵盤と外部 MIDI のみ）、画面鍵盤のオクターブ移動（現状 MIDI 48〜72 固定）、物理 MIDI デバイスでの接続・発音・聴感確認、ループフェード適用範囲がブロック境界を跨ぐ場合に境界を含むブロック内だけへ適用される点、内側エンジン（`MidiSynth`）のノートオフにリリースランプが無い点（試聴シンセ側には有り）等。

### 8.4 VST3 UI 仕上げ（T41）

- **OS ファイル選択:** プラグインラックのパス欄横に `参照...`（`daw-pick-vst3`）。既存 `cx.prompt_for_paths` を
  `files: true, directories: true` で呼び、選択結果を `normalize_vst3_selection` で正規化します
  （内部 `.so`/`.dll` は祖先の `.vst3` バンドルディレクトリへ。バンドル/ディレクトリはそのまま）。
  非同期結果を `ShellState::vst3_plugin_path` と入力欄へ反映し、そのまま `daw.insert_vst3_plugin` を
  実行します。キャンセルは状態を変更せずメッセージ、失敗は error_card です。
- **パラメータ UI:** 末尾プラグインを対象に `PluginHost::list_parameters` / `parameter_string` を
  遅延キャッシュ（対象変更・値変更で再読込）。Inspector 幅 288px 向けに、検索フィルタ＋最大 48 件表示＋
  208px の内部スクロールで 2625 件（sfizz.vst3 実測）でも軽量に保ちます。行はタイトル/ID/現在値/
  表示文字列/フラグ（PGM/BYP/LIST/RO/AUTO）を表示し、選択行で −/＋（連続値 0.02 または
  `1/step_count`）・数値入力（0.0〜1.0）・適用を提供。program change/bypass は「特殊」ボタンへ
  分離（主一覧から除外）。既存の手動 key/value フォールバック（`daw-apply-param`）も保持します。
- **プログラム/ユニット:** `list_programs` を対象プラグインごとにキャッシュし、リスト前/次選択・
  総リスト/総プログラム数・現在リスト名・プログラム番号入力＋読込を提供。program list data を
  返さないプラグイン（例: sforzando）はその旨を明示します。読込は `select_program(id, list_id, index)`。
  sfizz.vst3 実測は 16 lists / 2048 programs。
- **ユーザープリセット:** `crates/kss-app/src/preset.rs` が `KSS_PRESET_DIR` → `$XDG_DATA_HOME/kernel-sound-studio/presets`
  → `$HOME/.local/share/kernel-sound-studio/presets` → 一時ディレクトリの順で保存先を解決し、
  `presets.json`（plugin_id / plugin_name / format / state_base64 / created_at UTC）を読み書きします。
  保存は現在状態（`save_plugin_state`）の Base64、読込は `load_plugin_state`、削除は同一 plugin_id+name を
  対象にします。破損 JSON・破損 Base64・対象外プラグインは既存編集を保持して明示エラー。書き込みは
  一時ファイル＋rename で、破損ファイルは上書きしません。
- **エディタ開閉:** プラグインカードに `エディタを開く/閉じる`（`daw-editor-toggle`）。`open_editor(id)` の
  X11 ウィンドウ ID を `ShellState::open_editors` に保持し、カードに `window 0x...` を表示します。
  `$DISPLAY` 未設定は error_card（Wayland ネイティブは非対応、X11/XWayland 固定）。プロファイル切替
  （`activate_profile`）・プラグイン削除（`remove_last_plugin`）・ウィンドウ終了
  （`on_window_should_close` 許可時）・`Drop for ShellState` で `close_all_editors()` を呼びます。
- **ShellState API:** `plugin_parameter_list` / `plugin_parameter_string` / `set_plugin_parameter_by_id` /
  `set_last_plugin_bypass` / `plugin_program_list` / `select_plugin_program` / `set_last_plugin_parameter` /
  `save_current_preset(_in)` / `load_plugin_preset(_in)` / `delete_plugin_preset(_in)` /
  `open_plugin_editor(_with_display)` / `close_plugin_editor` / `editor_window` / `close_all_editors`。
- **テスト:** `crates/kss-app/tests/vst3_ui.rs` が実 sfizz.vst3 で パラメータ列挙・設定、プログラム選択、
  プリセット保存/読込/削除/破損、エディタ開閉（DISPLAY=:0 は実 X11 ウィンドウ、DISPLAY 未設定は
  エラー）、project v2 往復、`.so` 正規化を検証（env/worker 不在は理由付きスキップ）。`preset.rs` の
  単体テストがディレクトリ解決・往復・更新・削除・破損非上書きを検証します。DAW スモークにも
  実 VST3 の params/programs/preset/editor 確認を追加しています。

### 8.3 DAW＋Retro 統合（T37）

- **単一状態/コンテナ:** `kss-container-daw::DawState` がタイムライン・ミキサー・MIDI ノート・
  プラグインチェーン・SFZ 設定・ビット低減・16 ステップパターン（選択ステップ、パターン
  Undo/Redo、試聴、ライブスケジュール）をすべて所有します。既定ビット低減は統合後
  **8 bit / 24 kHz ON**（DAW / Retro 共通）。`DawContainer` が唯一のコンテナ登録で、
  `kss-container-retro` は型・関数・pattern の薄い互換エイリアスです。
- **プロファイル/マニフェスト:** `DAW_PROFILE`（`DAW_EDITOR_MANIFEST`）に `daw-timeline` /
  `audio-waveform` / `daw-piano-roll` / `daw-pattern`（パターン / SFZ）/ `daw-mixer` /
  `daw-plugin-rack` / `daw-bit-reduction` / `daw-keyboard` を集約。UI のプロファイル選択は
  **DAW / Score の 2 つ**で、`--profile retro` は `ProfileId::Retro` を `Daw` に正規化する
  後方互換エイリアスとして統合 DAW ワークスペースを起動します。`RETRO_PROFILE` /
  `RETRO_EDITOR_MANIFEST` / `RETRO_EDITOR` は DAW 側のエイリアスです。
- **コマンド:** 既存の `daw.*`・`retro.*` を同一 `DawState` へルーティングし、
  `daw.pattern_clear` / `daw.pattern_undo` / `daw.pattern_redo` / `daw.pattern_note_*` /
  `daw.pattern_velocity_*` / `daw.pattern_preview` を追加しています。
- **UI:** `daw-pattern` / 旧 `retro-view` は同じ `RetroViewPanel`（タブ名「パターン / SFZ」）で
  描画し、鍵盤は `daw-keyboard` に一本化（`retro-keyboard` は廃止）。プロファイルタブと
  `Scene` は DAW/Score の 2 系統で、Retro のテーマ/パレットはテーマ `retro` として残ります。
- **永続化:** 保存は `daw_document` + `daw_settings`（`pattern` / `selected_step` を含む）に
  統合し、`retro_document` / `retro_settings` は `null` を出力。旧 v2 Retro スロットの移行、
  および旧 v2 で DAW/Retro 両ドキュメント/設定がある場合の DAW 優先・Retro ノート/パターン
  取り込みに対応します。T36 の VST3 プラグインレコード形式（`format: "vst3"`）は維持します。
- **検証:** `project_file` 統合往復・旧 Retro 移行・両ドキュメントマージ、`host_integration`
  プロファイル/パネル/コマンド統合、`daw_profile` / `retro_profile` / `realtime_keyboard` /
  `daw_integration` の更新、および `--smoke --profile daw|score|retro` で確認します。
  スモークログは `profile=<effective> requested=<要求名> effective=<正規プロファイル>` を出力し、
  `--profile retro` では `requested=retro effective=daw` になります（要求名は互換入力、
  effective が実際に初期化されたワークスペース）。

### 8.4 VST3ワーカー拡張（T39）

- **プロトコル追加:** `kss-vst3-worker` に `LIST_PARAMS` (8: id/title/short_title/units/step_count/default_normalized/current_normalized/flags)、`GET_PARAM_STRING` (9: `getParamStringByValue`)、`LIST_PROGRAMS` (10: `IUnitInfo` の unit / program list / program name、未対応は空)、`SELECT_PROGRAM` (11: program change パラメータ経由、範囲外・未対応は明示エラー)、`SET_BYPASS` (12: `kIsBypass` パラメータ、未対応は明示エラー)、`LIST_BUSES` (13: 入力/出力バス、チャンネル数、bus type、flags、speaker arrangement) を追加しました。既存の LOAD/PROCESS/SAVE_STATE/LOAD_STATE/SET_PARAM/SIMULATE_CRASH/SHUTDOWN は不変で、メインの framed protocol と型は `crates/kss-plugin-host` で整合させています。`IComponentHandler`／`IComponentHandler2` に加え `IUnitHandler`／`IUnitHandler2` を実装し、パラメータ名解決は UTF-8 のタイトル/短縮名（大小文字無視）と id 指定に対応しました。
- **Rust API:** `PluginHost` に `list_parameters` / `parameter_string` / `list_programs` / `select_program` / `set_bypass` / `list_buses` を追加し、`PluginParameterInfo`（`is_bypass` / `is_program_change` / `can_automate` 等の flags ヘルパ）、`PluginProgramsInfo`（units / lists / programs）、`PluginBusLayout`（inputs / outputs、`is_multi_output` / `total_output_channels`）等を re-export しました。参照モック等の未対応ワーカーでは明示エラー（`InvalidInput`）になります。T40（`IPlugView`）と T41（OSダイアログ・パラメータ/プリセット管理 UI）はこの API を利用できます。
- **複数出力バス方針:** `CMD_PROCESS` の出力はモノ/ステレオの単一インターリーブのため、ワーカーは**全ての出力バスを処理した上で合算**します。ステレオ要求では各バスを ch0→L / ch1→R（モノバスは両方へ複製）として加算し、モノ要求では各バスの全チャンネル平均を加算します。3ch 以上のチャンネルは現状無視（サラウンド個別ルーティングは未対応）。入力バスはバス0のみホスト音声を受け取り、他入力バスは無音、Noteイベントは出力バス0へ送ります。`LIST_BUSES` で全バスを報告します。
- **実測（sfizz.vst3）:** latency=0、NoteOn 非無音 peak=0.271813 / rms=0.164552、state 109 bytes（保存→復元・決定性・クラッシュ隔離→自動復旧を確認）、params=2625（id0=Volume、display `"0.0 dB"`、bypass id=1000、program change params=16）、programs: units=18 / lists=16（各128プログラム、先頭 `Program Changes` / `Program 1`）、buses: inputs=0 / outputs=1（`Output`, 2ch, stereo arrangement `0x3`, multi=false）。program 選択と bypass ON/OFF の normalized 変化も確認しました。
- **実測（他社VST3: sforzando）:** 追加検証は環境変数指定時のみ実行し、bwrap で `/opt/Plogue/Aria` 依存を解決してロードしました。params=2593（bypass id=9000 / `Bypass`、param0=`MACRO_000`）、programs: units=0 / lists=0（`select_program` は明示エラー）、buses: inputs=0 / outputs=1（`Stereo Output`, 2ch, stereo `0x3`）、デフォルトは SFZ 未ロードのため無音（peak=0.0）。state 281 bytes の保存→復元と、set_parameter/bypass による保存状態変化を確認しました（sforzando の clap-wrapper は `getParamNormalized` を即時更新しないため、設定確認は状態差分で実施）。
- **制約・残課題:** 実プラグイン検証は sfizz.vst3 と sforzando のみ。複数出力バスを実際に持つプラグインでの合算動作は未実測（本検証の2プラグインは1出力バスのみ）。`IPlugView` GUI（T40）、OSダイアログ・パラメータ/プリセット管理 UI（T41）、Windows 向けワーカー（T43 で CI 検証前提のビルド整備、macOS は対象外）、プリセットファイルの直接入出力、program list data 経由の選択（現状 program change パラメータ経由）は残課題です。

### 8.5 VST3エディタ（T40 / IPlugView X11埋め込み）

- **ホスト構成:** `kss-vst3-worker` の `CMD_OPEN_EDITOR (14)` が
  `IEditController::createView(kEditor)` で `IPlugView` を取得し、X11 トップレベル
  ウィンドウ（タイトル `<プラグイン名> - KSS VST3 Editor`）内に XEmbed 用の子親
  ウィンドウを作成して `IPlugView::setFrame(IPlugFrame*)` →
  `attached(X11EmbedWindowID)` を行う。戻り値はトップレベル X11 ウィンドウ ID
  （`u64`）。`CMD_CLOSE_EDITOR (15)` は `setFrame(nullptr)` / `removed()` /
  `release()` 後に X11 ウィンドウを破棄し、プラグイン本体・音声処理は生存させる。
  `SHUTDOWN`／プロセス終了でも確実に閉じる。
- **フックとスレッドモデル:** `IPlugFrame::resizeView` を実装し、`queryInterface` で
  `IPlugFrame` と Linux `IRunLoop`（FD ハンドラ／タイマ）を返す。X11 イベントループと
  `IRunLoop` は**別スレッド**で処理し、メインの stdio プロトコルループは
  ブロックしない。そのためエディタ表示中も `PROCESS` / `SET_PARAM` /
  `LIST_PARAMS` / `CLOSE_EDITOR` 等が処理可能。stdout はプロトコル専用でログは stderr のみ。
  VST3 API に `openWindow` フックは無いため、X11 の `CreateNotify` 捕捉＋子ウィンドウの
  map＋`XEMBED_EMBEDDED_NOTIFY` で代替する。
- **クラッシュ時の挙動:** ワーカーが abort すると X 接続が切れ、X サーバがエディタ
  ウィンドウを破棄する。`PluginHost` は既存のクラッシュ検出・状態復旧経路で
  復旧し、復旧後にエディタを再オープンできる（ウィンドウ消滅と復旧回数をテストで確認）。
- **Rust API / エラー:** `PluginHost::open_editor(&mut self, id) -> Result<u64>` と
  `close_editor(&mut self, id) -> Result<()>` を追加。失敗は
  `PluginError::EditorUnavailable`。参照モック／非 VST3 ワーカーは明示エラー。
- **要件・制約:** `DISPLAY` が必要で、対応プラットフォームは `X11EmbedWindowID` のみ。
  Wayland 環境では **XWayland 経由**で動作するが、**ネイティブ Wayland 埋め込みは
  未対応**。オフスクリーン描画・画像取得は未対応。二重オープン、未オープン
  クローズ、X11 非対応プラグイン、`DISPLAY` 未設定は明確なエラーになる。
  X11 ヘッダ／ライブラリは `libx11-dev`（CI の apt 手順に追記）または
  `KSS_X11_INCLUDE_DIR` / `KSS_X11_LIB_DIR` で指定し、`build.sh` が `-lX11` でリンクする。
- **テスト:** 統合テストは `DISPLAY` 未設定、`KSS_VST3_EDITOR=skip`、`xwininfo`
  不在／到達不能、環境変数未設定で理由付きスキップ。実 `sfizz.vst3` + `DISPLAY=:0`
  で open_editor → `xwininfo -root -tree` / `-id` によりウィンドウ存在・タイトル・
  子ウィンドウ（`sfizz` 936x975）を確認。表示中の PROCESS 非無音・SET_PARAM・
  LIST_PARAMS、表示中クラッシュ隔離→ウィンドウ消滅→自動復旧、close_editor 後の
  ウィンドウ消滅・プラグイン生存を検証。実測: window `0x800001`（`sfizz - KSS VST3
  Editor`）、表示中 peak=0.271813 / rms=0.164552、params=2625、SET_PARAM 後表示
  `-7.2 dB`、クラッシュ復旧 recovery_count=1 / peak=0.271813、close 後 plugin_alive=true。
- **残課題:** T41 のアプリ側エディタ埋め込み UI（X11 Window ID の受け渡し・配置・
  OS ダイアログ）、sforzando 等他社プラグインのエディタ検証、ネイティブ Wayland
  埋め込み、オフスクリーン／スクリーンショット取得、Windows ワーカー（macOS は対象外）。T43 で Linux 配布物の VST3 worker 同梱・AppImage・Windows 向けビルドスクリプト/CI を追加。

### 8.6 音MAD 音声 MVP（T51）

根拠: [ADR-0012](decisions/0012-mad-audio-support.md)、詳細: [音MAD 音声 MVP 仕様](mad-audio-spec.md) / [手動検証チェックリスト](manual-checklist.md)

- **スコープと UI:** DAW プロファイルの Center タブに **音MAD**（`daw-mad`、タブ順 4）を追加しました。`kss-app::ui::PanelKind::Mad` と `kss-app::mad_ui::MadPanel`（`mad-panel`）が GPUI で描画し、Score プロファイルには出しません。対象は **Audio-only** で、動画・映像・字幕・画面効果の UI／データ／書出は持ちません。8 パッド、16 ステップパターン、波形、スライス一覧、スライスインスペクタ、Undo/Redo、試聴、WAV 書出を 1 パネルにまとめます。
- **クレート境界:** 新規 `kss-mad` が GPUI 非依存のモデル（`MadSlice` / `MadStep` / `MadPattern` / `MadState`）、最大 128 件のスナップショット Undo/Redo、`daw_settings.mad` JSON 変換、決定論的レンダリングと WAV 書出を所有します。DSP・デコードは `kss-engine::mad_dsp`、DAW／メディア統合は `kss-container-daw::mad`（`DawState` が `MadState` を所有）が担い、`kss-app::mad_ui` は UI と操作だけを担当します。
- **非破壊スライス:** 取り込んだ音声は既存 `MediaStore` に原本バイト列のまま登録し、スライスは `MediaId` とネイティブ SR の `start`/`end`、`pitch`（-24..=24 半音）、`stretch`（0.25..=4.0）、`reverse`、`gain_db`（-60..=24 dB）、`fade_in`/`fade_out`（出力フレーム）、`normalize` の参照・パラメータとして保持します。`MediaStore` 登録は append-only で Undo しません。
- **形式と任意 ffmpeg:** WAV は内蔵 `decode_wav` で完結し、ffmpeg なしで読込・編集・試聴・WAV 書出ができます。MP3 / FLAC / OGG / M4A は先頭バイトのシグネチャ判定後、任意の外部 ffmpeg を `KSS_FFMPEG` → `PATH` の順で探し、別プロセス（シェル不使用、`pipe:0` → `pipe:1` の `wav`/`pcm_f32le`、stdin 書き込みは別スレッド）でデコードして内蔵デコーダで読みます。ffmpeg は同梱・自動取得せず、`KSS_FFMPEG` が不正な場合は `PATH` へフォールバックせず明示エラーです。UI の `mad-ffmpeg-status` は `resolve_ffmpeg()` の結果を表示します。圧縮形式のデコード結果は ffmpeg の版に依存します。
- **決定論的 DSP と自動スライス:** 抽出 → ステレオ化＋プロジェクト SR 変換（線形補間）→ ピッチ／ストレッチ（線形補間 varispeed `2^(p/12)` → 固定 OLA、フレーム 1024・ホップ 256・シフト付き Hann、倍率 0.0625..=16）→ リバース → フェード → 正規化 → ゲインの順序を固定し、乱数・時刻・並列順序に依存しません。クリップは最終 PCM16 量子化時のみです。サイレンス自動スライスは全チャンネル平均モノラルの 20 ms 窓／10 ms ホップ RMS、既定 -45 dBFS・150 ms ギャップ連結・20 ms パディング・100 ms 未満破棄で、1 履歴で追加します。有音区間が無い場合は状態を変えずエラーです。
- **パターン・試聴・書出:** 8 パッド（click で試聴、Shift+click で選択スライス割当）と 16 ステップ（`{on, slice, pitch, velocity}`、BPM 20..=400、実効ピッチは `slice.pitch + step.pitch` を ±24 にクランプ、振幅は `velocity / 127`）を編集します。パターンはプロジェクト SR・ステレオでオフライン合成し、ループ `step_frames = max(1, round(sr * 60 / bpm / 4))` × 16、書出はループ 1..=64 で末尾超過を切り捨て、`write_wav_file_pcm16` の原子的書込を使います。試聴は `BufferBlockSource` を既存の実時間出力へ渡し、通常の編集リフレッシュで差し替えないよう保護します。専用のリアルタイム DSP スレッドや常駐ワーカーは追加していません。
- **永続化と互換:** プロジェクト v2 の `daw_settings.mad`（`version: 1`、`slices` / 8 要素 `pads` / `pattern` 16 ステップ＋`selected_step`）に保存します（詳細は [project-format](project-format.md)）。v2 設定オブジェクトで `mad` 欠落／`null` は空の既定状態、v1 など設定スロットが無い場合は現在の MAD 状態を保持します。旧 `retro_settings.mad` は互換読込し、競合時は `daw_settings` を優先して警告します。不正な `mad` はプロジェクト読込全体を拒否し、現在の編集を保持します。読込後の MAD 履歴は空、`selected_slice` は保存しません。プロジェクトを開くだけでは圧縮メディアを再デコードしません。
- **UI／API と制約:** `DAW_EDITOR_MANIFEST` に `daw-mad` パネルと `mad.*` コマンド（`import_audio` / `auto_slice` / `add_slice` / `update_slice` / `delete_slice` / `assign_pad` / `select_slice` / `select_step` / `pattern_toggle` / `pattern_set_slice` / `pattern_set_pitch` / `pattern_set_velocity` / `pattern_set_bpm` / `pattern_clear` / `preview` / `stop` / `export_wav` / `undo` / `redo`）を登録し、`mad.undo` / `mad.redo` に `ctrl+z` / `ctrl+shift+z` を表示用に付与します。MAD パネルにフォーカスがある間の Undo/Redo アクションは MAD 履歴へ向きます。現状、デコード・自動スライス・合成・書出・ffmpeg 実行は UI イベント内の同期処理で、OS ダイアログ待機のみ非同期です。背景ジョブ化、波形フェードハンドルのドラッグ、自動スライス範囲の適用前プレビュー UI、パッド解除ボタン、名前編集入力、パッド→ステップ割当 UI、複数パターン／チェイン／スイングなどは残課題です。
- **検証:** `kss-engine` の `mad_dsp` 単体テスト、`kss-mad` の状態／JSON／レンダリングテスト、`kss-container-daw/tests/mad_integration.rs`、`kss-app/tests/mad_shell.rs`、`kss-app` の `mad_ui` 補助ロジック単体テスト、DAW スモークの `run_mad_smoke`（WAV 取込→ピーク→編集→Undo/Redo→レンダ／WAV 書出→Null 出力試聴→プロジェクト往復）で確認します。実オーディオ聴感、ffmpeg 不在時の拒否と任意 ffmpeg がある場合の各形式取込、Windows 実機、GUI 操作は [手動検証チェックリスト](manual-checklist.md) の音MAD 節で確認します。

## 9. 配布・回帰検証・性能ベースライン（T22）

根拠: [ADR-0010](decisions/0010-distribution-and-sfizz-bundling.md)、詳細は [配布](distribution.md) / [パフォーマンス](performance.md) / [手動検証チェックリスト](manual-checklist.md)

- 配布物は `scripts/package.sh` が生成します（Linux tar.gz、任意で AppImage、Windows ZIP）。`.github/workflows/release.yml` はタグ push（`v*`）または `workflow_dispatch` で両 OS の成果物をビルドしてアップロードし、タグ時は GitHub Release へ添付します。既存 CI（fmt / clippy / test / Verovio オラクル）は不変です。
- sfizz バイナリ（`sfizz_render` / `sfizz.clap`）はリポジトリへコミットせず、パッケージング時に取得できた場合のみ BSD-2-Clause ライセンスと一緒に同梱します。取得できない場合は SKIP を明示して継続します。`kss-clap-worker` は `native/clap-worker/build.sh`（g++ のみ）で都度ソースビルドします。Windows 向けワーカーは未整備です。
- ヘッドレス Wayland 回帰は `scripts/screenshot-wayland.sh`（Xvfb 上の weston x11-backend、ソフトウェアレンダリング）が担当し、ツールが無い環境では理由付きでスキップします。weston の headless-backend は `wl_seat` を提供せず GPUI が起動時に panic するため使いません。また weston は wlr-screencopy 非対応のため grim では撮影できず、撮影は X11 root ウィンドウを ImageMagick `import`（フォールバック `xwd`＋`convert`）で行います。CI の `wayland-screenshot` ジョブは `continue-on-error` で、成果物をアップロードします。
- 性能ベースラインは `scripts/perf-baseline.sh` がスモークの `startup+smoke elapsed` / `peak_rss` / `latency` を集計し、緩めの閾値（既定 1.5 倍）でレポート／任意で退行チェックを行います。Wayland 実機の目視・IME・マウス、実オーディオ聴取、Windows 実機、MuseScore オラクル、sfizz 実機の確認は [手動検証チェックリスト](manual-checklist.md) に残します。
- 検証確定（T27）: Release ワークフロー（`workflow_dispatch`）の Linux tar.gz／Windows ZIP ジョブが成功し、両アーカイブの SHA-256 検証と内容確認（実行ファイル・`licenses/`、Linux は `kss-clap-worker` と取得できた sfizz バイナリ）を行いました。CI は全ジョブ（Linux/Windows の fmt／clippy／test、Wayland feature、Wayland screenshot、perf baseline）が成功し、Wayland スクリーンショット PNG（190603 bytes）、性能ベースラインの `--mode check`（全プロファイル `ok`、終了コード 0）、全ワークスペーステスト（217 passed／0 failed／2 ignored）を確認しました。手順と結果は [手動検証チェックリスト](manual-checklist.md) の T27 節にまとめています。

## 10. ライセンス方針

根拠: [ADR-0006](decisions/0006-licensing.md)

- 本体は OSS（Apache-2.0）として公開します。`gpui = "0.3.0"` と `gpui-component = "1.1.0"` はいずれも Apache-2.0 です。GPL の Zed 本体 `ui` / `workspace` クレートは流用しません。
- 音楽フォント Bravura は OFL（SIL Open Font License 1.1）に従って使用します。
- UI 書体 Instrument Sans / IBM Plex Sans JP / JetBrains Mono も SIL OFL 1.1 として同梱・登録し、ライセンス本文（`assets/fonts/OFL-*.txt`）を配布物へ含めます（[design-system](design-system.md)）。
- VST3 SDK は T36 の実測で現行固定 commit の `LICENSE.txt` が **MIT License**（Copyright (c) 2026 Steinberg Media Technologies GmbH）であることを確認しました（以前の ADR-0006 は GPLv3／Steinberg デュアル前提）。SDK はリポジトリへ同梱せずビルド時取得とし、MIT ライセンス写しを `native/vst3-worker/THIRD_PARTY_VST3_SDK_LICENSE.txt` に置きます。プロジェクト全体の配布ライセンスとの整合、GPLv3 を選ぶ場合の条件、Steinberg 商用ライセンス代替の要否は [ADR-0011](decisions/0011-vst3-sdk-worker-license.md) の Open Questions として Conductor／ユーザー確認を残します。sfizz、CLAP、外部エングレーバ等の条件・配布形態は ADR-0006 に従い、依存ライセンス一覧で追跡します。外部エングレーバはテスト用のみとし、製品動作には組み込みません。


## 11. UI デザインシステム（Refined Console v2・T31/T32）

根拠・資産記録: [デザインシステム](design-system.md)

- パレットは **glacial-ink**（Dark / Light）と **warm-tape**（Retro）。`kss-ui::ThemeTokens` が色・型・余白・角丸・寸法・モーション、`primitives` が状態付きボタン/タブ/バナー/空状態/エラーカード/progress/fader/鍵盤を提供します。単一アクセント（accent/focus/playhead）で、series 色はクロームに使いません。
- 書体は Instrument Sans（UI・表示・タイムコード）/ IBM Plex Sans JP（和文フォールバック）/ JetBrains Mono（数値・コード）を `assets/fonts/` に同梱し、`kss_ui::register_ui_fonts` が全プロファイル起動時に GPUI へ登録します（失敗時は Noto Sans CJK JP 等へフォールバックし panic しない）。
- シェルは既存の Center / Inspector 288px / Bottom 164px の DockArea 構成を維持し、トップバー 60px（中央トランスポート・34px Instrument Sans タイムコード）・フッター 28px、テーマ切替、無彩色タイムライン/静かなミキサー/画面鍵盤/Score/統合 DAW の「パターン / SFZ」、Score Canvas のトークン追従を適用しています。
- T37 で Retro を DAW に統合したため、プロファイル所有権は DAW / Score の 2 つに整理されました（`daw-pattern` を DAW の Center に追加、`retro-keyboard` を廃止、旧 `retro.*` は互換エイリアス）。それ以外のキーバインド・コマンド・スモーク手順は維持しています。`design/` のモックアップ/仕様はローカルのみ（gitignored）で、実装の正本は `docs/design-system.md` と `crates/kss-ui` です。
- T30 視覚レビュー反映: Score は `LayoutOptions::justify_systems`（既定 false、Score 表示でのみ有効）で小節をページ幅へ水平展開し、幅フィット＋上端基準表示、Bravura は `ttf-parser` の OTF アウトラインを Canvas Path として直接描画します。DAW は GUI 起動時のみデモ音源リージョンを追加して実波形ピークを表示し、統合された「パターン / SFZ」パネルは SFZ パスバー/16 ステップパッド、画面鍵盤は `layout_keyboard` による連続配置＋高コントラストラベルです。詳細と再撮影結果は [design-system §5-6](design-system.md) を参照してください。
- 残課題: hover/press の 120ms 補間とタブ内容の 200ms 切替（GPUI 標準の即時状態切替を使用）、ローディング進捗 UI（`progress_bar` は実装済みだが非同期スキャン UI は未接続）、フォーカスリングの外側 offset（GPUI border 代替）、Score 専用スクロールバー、波形キャッシュ/非同期デコード。詳細は [design-system §7](design-system.md) を参照してください。
