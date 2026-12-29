# ADR-0012: 音MAD 音声 MVP の採用手法（Audio-only・WAV 組込・任意 ffmpeg・決定論的 OLA）

- Status: Accepted
- Date: 2026-12-27

関連: [ADR 一覧](README.md) / [音MAD 音声 MVP 仕様](../mad-audio-spec.md) / [アーキテクチャ](../architecture.md) / [プロジェクト形式](../project-format.md) / [ADR-0002](0002-compile-time-container-profiles-external-worker.md) / [ADR-0005](0005-non-destructive-media-time-tempo-command-undo.md) / [ADR-0006](0006-licensing.md) / [ADR-0010](0010-distribution-and-sfizz-bundling.md) / [README](../../README.md)

## Context

DAW プロファイルに、音声素材を切り刻んでパッド／ステップパターンで鳴らし、WAV へ書き出す **音MAD 音声ワークフロー** の MVP を追加しました。要件は次の通りです。

- 対象は **音声のみ（Audio-only）**。動画・映像・字幕・画面効果は扱わない。
- DAW の Center タブとして `daw-mad`（表示名 `音MAD`）を追加する。Score プロファイルには出さない。
- WAV は組込みで扱い、MP3 / FLAC / OGG / M4A は **任意・非同梱の ffmpeg** がある場合のみ利用できる。
- スライスは非破壊メディアへの参照（`MediaId`）＋ `start` / `end` / `pitch` / `stretch` / `reverse` / `gain_db` / `fade_in` / `fade_out` / `normalize` で表現する。
- 8 パッドと 16 ステップパターン（BPM・スライス・ピッチ・ベロシティ）、Undo/Redo、WAV 書出、プロジェクト v2 の `daw_settings.mad` 永続化を提供する。
- タイムストレッチ／ピッチは **決定論的な OLA／varispeed** で行い、無音区間からの自動スライスを提供する。

既存方針との整合が論点になります。

- 元メディアは不変で、編集は参照とパラメータ、Undo/Redo はコマンド履歴（[ADR-0005](0005-non-destructive-media-time-tempo-command-undo.md)）。音声編集（`kss-audio-editor`）や DAW タイムラインと同じ非破壊原則を守ります。
- 重い処理・外部ツールはリアルタイムスレッドから切り離す（[ADR-0002](0002-compile-time-container-profiles-external-worker.md)）。ffmpeg は別プロセス実行であり、Rust ワークスペースへ FFI やバイナリを直結しません。
- 外部ツールの同梱・ライセンス管理は既存の sfizz 方針（[ADR-0006](0006-licensing.md) / [ADR-0010](0010-distribution-and-sfizz-bundling.md)）と同様に、取得・版・ライセンスの責任をアプリ側へ抱え込まない形とします。ffmpeg はビルド構成によりライセンス条件が変わるため、特に同梱しません。
- 既存の DAW／Retro パターンは `daw_settings.pattern`（16 ステップ、ノート番号ベース）として統合済みです。音MAD のパターンはスライス参照・ピッチ・固有 BPM を持つ別物なので、上書きせず独立した `daw_settings.mad` として共存させます。

## Decision

詳細な UI・スキーマ・DSP 式・公開 API は [音MAD 音声 MVP 仕様](../mad-audio-spec.md) に定めます。決定の骨子は次の通りです。

- **スコープは Audio-only に限定する。** 動画・映像・字幕・画面効果の UI／データ／書出は追加しません。DAW プロファイルの Center タブに `panel_id: "daw-mad"`、表示名 `"音MAD"` を追加し、`PanelKind::Mad` と `MadPanel`（`kss-app::mad_ui`、ID `mad-panel`）を GPUI シェルへ写像します。Score プロファイルには出しません。
- **状態・モデル・DSP をクレート境界で分ける。**
  - `kss-mad`（新規クレート）が GPUI 非依存のデータモデル（`MadSlice` / `MadStep` / `MadPattern` / `MadState`）、コマンド的操作と Undo/Redo、`daw_settings.mad` JSON 変換、スライス／パターンのレンダリングと WAV 書出を所有します。
  - `kss-engine::mad_dsp` が GPUI 非依存の決定論的 DSP とデコード（内蔵 WAV／任意 ffmpeg）を提供します。専用の `ffmpeg` モジュールや外部プロセスワーカーは追加しません。
  - `kss-container-daw::mad` が `kss-mad` を既存の `DawState`・非破壊 `MediaStore` へ統合し、`kss-app::mad_ui` は GPUI 描画と操作だけを担います。`kss-mad` は GPUI にも `kss-container-daw` にも依存しません。
- **スライスは非破壊参照とする。** `MadSlice` は既存 `MediaStore` の `MediaId` と `start` / `end`（元メディアのネイティブ SR フレーム、`start < end`、既知なら `end <= frame_count`）、`pitch`（半音 -24..=24）、`stretch`（倍率 0.25..=4.0）、`reverse`、`gain_db`（-60..=24 dB）、`fade_in` / `fade_out`（出力フレーム）、`normalize` を持ちます。原本バイト列は変更せず、プロジェクトには既存の非破壊メディア規則で保存します。取り込んだ音声は `MediaStore` に append-only で登録し、Undo では原本を削除しません。
- **WAV は組込み、ffmpeg は任意・非同梱とする。** WAV（PCM 8/16/24/32-bit、IEEE float 32/64-bit、`WAVE_FORMAT_EXTENSIBLE`）は内蔵の `kss-engine::decode_wav` で外部依存なく完結します。MP3 / FLAC / OGG / M4A は先頭バイトのシグネチャで判定し、`KSS_FFMPEG` または `PATH` 上の ffmpeg を別プロセス（引数配列、シェル不使用）で実行し、標準出力へ `wav` / `pcm_f32le` を出させて内蔵デコーダで読みます。ffmpeg の標準入力への書き込みはパイプ詰まりを避けるため別スレッドで行います。リポジトリ・配布物への同梱、自動ダウンロード、ffmpeg ライセンスの取り込みはしません。`KSS_FFMPEG` が設定されて不正な場合は `PATH` へフォールバックせず明示エラーにし、ffmpeg 不在時は WAV だけが動作します。圧縮形式のデコード結果は ffmpeg の版に依存するため、決定論性の保証は WAV 経路（および同一 ffmpeg 内）に限定します。
- **ピッチ／ストレッチは決定的な固定 OLA ＋線形補間 varispeed で実装する。**
  - ピッチ `p` は `r = 2^(p/12)` の varispeed リサンプル（線形補間、`step = r`、範囲外ゼロ）で高さを変え、次に固定 OLA で目標長 `round(L * stretch)` へ戻します。
  - OLA はフレーム長 1024、合成ホップ 256、シフト付き Hann 窓、重み合計による正規化で、適応探索・相互相関・位相推定を持ちません。OLA 倍率は `0.0625..=16.0` を受理し、`pitch == 0 && stretch == 1.0` はバイパスします。
  - レンダ順序は「抽出 → ステレオ化＋プロジェクト SR 変換 → ピッチ/ストレッチ → リバース → フェード → 正規化 → ゲイン」に固定し、乱数・時刻・並列順序に依存しません。クリップは最終 PCM16 量子化時のみ行います。
- **サイレンス自動スライスを決定的アルゴリズムで提供する。** 全チャンネル平均のモノラルに対する 20 ms 窓／10 ms ホップ RMS を閾値（既定 -45 dBFS）で判定し、150 ms 未満の無音ギャップは連結、20 ms パディング、100 ms 未満は破棄します。UI は既定パラメータの一部（threshold -45 dBFS、最小スライス長 100 ms）で呼び出し、API は `SilenceDetectParams` で全パラメータを指定できます。結果は 1 コマンドでスライス追加し Undo 可能にします。有音区間が無い場合は状態を変更せず明示エラーにします。
- **8 パッドと 16 ステップパターンを独立スキーマで保存する。** `daw_settings.mad`（`version: 1`）は `slices[]`、`pads`（8 要素、`null` またはスライス ID）、`pattern`（`bpm` 20..=400、`selected_step`、16 件の `{on, slice, pitch, velocity}`）を持ちます。`selected_step` は欠落時 0 として読まれ、保存時は常に書き出します。ステップの実効ピッチは `slice.pitch + step.pitch` を -24..=24 にクランプし、ベロシティは振幅 `velocity / 127` に掛けます。`daw_settings.mad` が存在しない／`null` の v2 設定オブジェクトは空の既定状態として読み込みます。v1 など設定スロット自体が無いプロジェクトは現在の MAD 状態を保持します。旧スロット `retro_settings.mad` も互換読込し、両方にある場合は `daw_settings` を優先して警告を返します。型・範囲・ID 重複・メディア存在・参照整合の不正はプロジェクト読込全体を拒否して現在の編集を保持します。`selected_slice` は表示用のため永続化しません。
- **編集はコマンド履歴で Undo/Redo する。** スライス追加／更新／削除（参照解除と復元を原子的に）、自動スライス、スライス分割、パッド割当、ステップ編集、パターンクリア、BPM 変更を最大 128 件の履歴で扱います。メディアストアへの原本登録は append-only で Undo せず、試聴・選択・書出は履歴対象外とします。失敗した操作は履歴に積まず状態を変更しません。MAD パネルにフォーカスがある間の `Ctrl+Z` / `Ctrl+Shift+Z` は `mad.undo` / `mad.redo` へルーティングします。
- **WAV 書出は決定論的・原子的に行う。** 現在のパターンを指定ループ回数（1..=64）分、プロジェクト SR・ステレオ・PCM16 WAV へオフライン合成し、末尾を超える残響は切り捨てます。既存の原子的書込（`write_wav_file_pcm16`、一時ファイル＋rename）を使い、失敗時に既存ファイルを壊しません。
- **試聴は既存の live audition 経路へオフライン合成バッファを渡す。** `BufferBlockSource` を既存の実時間出力へ差し替え、通常の編集リフレッシュで MAD 試聴音源が置き換わらないよう保護します。MAD 用のリアルタイム DSP スレッドや常駐ワーカーは追加しません。
- **UI と API の境界を明示する。** `DAW_EDITOR_MANIFEST` に `daw-mad` パネルと `mad.*` コマンド（`import_audio` / `auto_slice` / `add_slice` / `update_slice` / `delete_slice` / `assign_pad` / `select_slice` / `select_step` / `pattern_toggle` / `pattern_set_slice` / `pattern_set_pitch` / `pattern_set_velocity` / `pattern_set_bpm` / `pattern_clear` / `preview` / `stop` / `export_wav` / `undo` / `redo`）を追加します。インスペクタやパッド／ステップの編集は UI から対象と引数を指定して `ShellState` / `DawState` API を呼び、引数なしで実行できる一部コマンド（Undo/Redo・自動スライス・ステップ切替・パターンクリア・試聴／停止）は `execute_command` にも対応します。MAD のデコード・自動スライス・レンダリング・WAV 書出は現状 UI イベント／コールバック内で同期的に実行し、OS のパス選択ダイアログだけが非同期です。UI をブロックしない背景ジョブ化は将来課題です。

## Consequences

- 良い点:
  - WAV だけで音MAD の取り込み・スライス・パッド／パターン編集・Undo/Redo・試聴・WAV 書出が外部依存なしで完結します。
  - 非破壊メディア・コマンド Undo・プロジェクト v2 の既存原則をそのまま踏襲し、DAW／Retro の既存機能やプロジェクトと共存できます。
  - ffmpeg を同梱しないことでライセンス・更新・配布サイズの負債を持ち込まず、利用者の環境にある ffmpeg を任意に使えます。
  - DSP が固定式・単一スレッド・乱数なしで、WAV 入力では出力 WAV のバイト一致をテストできます。
  - `daw_settings.mad` は独立フィールドで、既存プロジェクトは空状態として後方互換読込できます。
- トレードオフ／制約:
  - 固定 OLA と線形補間は音質面で限界がある（周期音のうなり、高域の折り返し、過渡のぼやけ）。高品質な WSOLA／位相ボコーダや帯域制限補間は将来課題です。
  - MP3 / FLAC / OGG / M4A は ffmpeg が無ければ明示エラーで利用できず、デコード結果は ffmpeg の版に依存します。
  - 動画・映像・字幕・画面効果は対象外のため、映像付きの音MAD 制作は別機能になります。
  - パターンは 1 本・16 ステップ・モノフォニック指定の MVP で、複数パターン、チェイン、スイング、自動化、MIDI パッド割当は未対応です。
  - 波形キャンバスは表示・クリック選択・分割位置指定までで、フェードハンドルのドラッグ編集、自動スライス範囲の適用前プレビュー UI、パッド解除ボタンは未接続です。
  - MAD のデコード・合成・書出は同期的に UI スレッドで実行されるため、大容量音声や長いパターンの書出では UI が待つことがあります。
  - 埋め込みメディアやデコードキャッシュによりメモリ／プロジェクトサイズは既存課題と同様に増えます。
  - ffmpeg の実行は環境依存（`PATH`／`KSS_FFMPEG`）で、Windows 実機や各コーデックの実動作確認は手動検証対象です。

## Alternatives

- **ffmpeg を同梱・自動取得する:** 全形式を単体で扱えるが、ライセンス条件（ビルド構成による）と更新・配布サイズの管理が重くなる。要件の「任意・非同梱」と ADR-0006 / ADR-0010 の外部ツール方針に反するため不採用。
- **MP3 / FLAC / OGG / M4A を純 Rust の追加クレートでデコードする:** 依存とライセンス・コーデック網羅の管理が増え、WAV 組込み＋任意 ffmpeg の切り分けを崩すため MVP では不採用。
- **WSOLA や位相ボコーダで高品質タイムストレッチする:** 探索窓や位相処理が複雑になり、決定論性の説明・実装・テストのコストが増す。MVP は固定 OLA で決定論性と単純さを優先し、将来の差し替え候補として残します。
- **スライスをレンダリング済み PCM としてプロジェクトへ保存する:** 非破壊・容量・Undo の原則に反し、元メディア参照＋パラメータの既存方針とも衝突するため不採用。
- **既存の `daw_settings.pattern`（Retro パターン）を拡張してスライスを扱う:** ノート番号ベースの既存データ・UI・互換読込を壊すため不採用。`daw_settings.mad` を独立させます。
- **スライス編集を波形への破壊的書き込みで行う:** Undo と非破壊編集の原則（ADR-0005）に反するため不採用。
- **動画・映像も含めた音MAD エディタにする:** 今回の受け入れ条件が Audio-only であり、動画デコード／描画の検証範囲が大きすぎるため対象外とします。

## Open Questions

- 固定 OLA の音質改善（WSOLA の探索範囲、位相ボコーダ、帯域制限リサンプラ）をどの段階で導入するか。
- MAD のデコード・自動スライス・合成・書出を背景ジョブ化し、進行中表示・キャンセル・世代ガードをどう設計するか。
- 波形上のフェードハンドルドラッグ、自動スライス範囲の適用前プレビュー、パッド解除／割当 UI、名前編集 UI をどこまで追加するか。
- 複数パターン／チェイン／スイング／パターン長変更、MIDI 鍵盤や外部コントローラへの 8 パッド割当を MVP 後にどう拡張するか。
- 圧縮形式のデコード結果の版差をどう記録・表示するか（ffmpeg バージョンのプロジェクトメタデータ保存の要否）。
- ffmpeg 不在時の導入手順をドキュメント／UI でどこまで案内するか（配布物には同梱しない方針は確定済み）。
- スライス削除で参照が外れたメディアの孤児掃除（明示的 GC コマンド）を将来入れるか。
- 音MAD の WAV 書出にテンポ・開始位置・末尾残響の含否オプションを追加するか（MVP はループ回数のみ＋末尾切り捨て）。
