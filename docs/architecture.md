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
