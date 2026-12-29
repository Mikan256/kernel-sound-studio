# 音MAD 音声 MVP 仕様（Audio-only）

[README](../README.md) / [アーキテクチャ](architecture.md) / [プロジェクト形式](project-format.md) / [ADR-0012](decisions/0012-mad-audio-support.md)

本書は、Kernel Sound Studio の DAW プロファイルに追加する **音MAD 音声ワークフロー（MVP）** の仕様です。
対象は **音声のみ（Audio-only）** です。動画の読込・プレビュー・書出、映像トラック、字幕・図形・画面効果は扱いません。
本書と [ADR-0012](decisions/0012-mad-audio-support.md) が実装・テストの基準であり、T51 で実装済みです。実装の入口は `crates/kss-mad`、`crates/kss-engine/src/mad_dsp.rs`、`crates/kss-container-daw/src/mad.rs`、`crates/kss-app/src/mad_ui.rs` です。

## 1. 目的とスコープ

- 音声素材（WAV 標準、必要に応じて MP3 / FLAC / OGG / M4A）を非破壊で取り込み、**スライス**を作る。
- スライスに **ピッチ・タイムストレッチ・リバース・ゲイン・フェード・正規化** を適用して発音素材にする。
- 8 個の **パッド** にスライスを割り当てて試聴し、16 ステップの **パターン**（BPM・スライス・ピッチ・ベロシティ）を組む。
- 編集は **コマンド経由の Undo / Redo** で行い、パターンを **WAV へ決定論的に書き出す**。
- 無音区間からスライスを自動生成する **サイレンス自動スライス** を提供する。
- プロジェクト v2 の `daw_settings.mad` に保存し、既存 DAW 機能（タイムライン／ミキサー／SFZ／プラグイン／ピアノロール）と共存させる。

明示的に **対象外**:

- 動画・画像・字幕・エフェクトの表示／編集／書出、音声以外のメディア、音声と映像の同期。
- 高度な音質補正（位相ボコーダ、機械学習による分離、自動ピッチ検出、テンポ自動解析）。
- 非破壊編集の上書き（元メディアは常に不変。スライス／パターンは参照とパラメータで保持する）。

## 2. 全体像

```text
音声ファイル ──► MediaStore（原本バイト列を SHA-256 の MediaId で非破壊保持）
                      │
                      ├─ WAV: kss-engine 内蔵デコーダ
                      └─ MP3/FLAC/OGG/M4A: 任意の外部 ffmpeg（非同梱・別プロセス）
                      ▼
              MadSlice（MediaId + start/end + pitch/stretch/reverse/gain/fade/normalize）
                      │  決定論的 DSP（線形補間 varispeed ＋ 固定 OLA）
                      ▼
              8 pads / 16-step MadPattern（BPM・slice・pitch・velocity）
                      │  オフライン合成
                      ├─► ライブ試聴（既存の live audition / 出力へ）
                      └─► WAV 書出（PCM16・原子的書込）
```

状態は `kss-mad::MadState` としてデータモデル・Undo/Redo・JSON 変換・レンダリングを実装し、DAW の単一状態（`kss-container-daw::DawState`）が所有します。DSP・デコードは GPUI 非依存の `kss-engine::mad_dsp`、UI は GPUI ネイティブ描画の `kss-app::mad_ui`（`MadPanel`）に置きます（[ADR-0002](decisions/0002-compile-time-container-profiles-external-worker.md)）。`kss-mad` は `kss-core` と `kss-engine` にのみ依存し、GPUI や `kss-container-daw` には依存しません。

## 3. UI（DAW Center タブ `daw-mad`）

### 3.1 パネルとタブ

- `kss-container-api` の `DAW_EDITOR_MANIFEST` に、`PanelSlot::Center` のパネルを追加する。
  - `panel_id`: `"daw-mad"`
  - `title`: `"音MAD"`（タブ名もこの文字列）
- `kss-app::ui::PanelKind` に `Mad` を追加し、`panel_kind("daw-mad") => PanelKind::Mad` とする。
- DAW プロファイルの Center タブ順は既存の安定ソートに従い、`daw-timeline`(0) → `audio-waveform`(1) → `daw-piano-roll`(2) → `daw-pattern`(3) → **`daw-mad`(4)** とする。
- プロファイルは DAW / Score の 2 系統のまま（Score には表示しない）。旧 `retro` エイリアスでも DAW として表示される。
- パネルは音声波形・スライス・インスペクタ・パッド・ステップ・ツールバーだけを表示する。**動画領域・映像タイムライン・プレビュー画面は持たない。**

### 3.2 画面構成と操作

上から下へ、1 パネル内で次を配置する（狭幅時は縦スクロール可）。

1. **ツールバー（`mad-toolbar`）**
   - `音声を読込`（`mad-import-audio`）: OS ファイル選択（`cx.prompt_for_paths`）。WAV は常時、MP3/FLAC/OGG/M4A は ffmpeg がある場合のみ成功。失敗は `error_card` で理由を表示し、既存編集を変更しない。
   - `自動スライス`（`mad-auto-slice`）: 選択中メディア（無ければ最初のスライスのメディア／単一メディア）に、既定の自動スライス（§6、閾値 -45 dBFS・最小スライス長 100 ms）を実行する。
   - `Undo` / `Redo`（`mad-undo` / `mad-redo`）: MAD 履歴を操作。`Ctrl+Z` / `Ctrl+Shift+Z` は MAD パネルにフォーカスがある間 `UndoEdit` / `RedoEdit` アクション経由で `mad.undo` / `mad.redo` 相当（`mad_undo` / `mad_redo`）へルーティングする。選択不可時はアイコンを半透明で表示する。
   - `試聴` / `停止`（`mad-preview` / `mad-stop`）: `mad_preview` は選択中スライスがあればそのスライス、無ければパターン 1 ループをオフライン合成して試聴する。API にはパターン指定の `mad_preview_pattern` / スライス指定の `mad_preview_slice` もある。停止は既存の出力停止／フェード経路を使う。
   - `WAV 書出`（`mad-export-wav`）: ツールバーのループ回数入力（`mad-export-loops`、既定 1、1..=64）を使い、OS 保存ダイアログ（`cx.prompt_for_new_path`、既定名 `mad.wav`）で保存先を指定して PCM16 WAV を書き出す（§7.3）。不正なループ回数はダイアログを開かず `error_card`。
   - `BPM` 数値入力（`mad-bpm-input`、20.0..=400.0、既定 120.0、Enter／Blur 確定）。
   - ffmpeg 状態表示（`mad-ffmpeg-status`）: パネル生成時に `kss_engine::resolve_ffmpeg()` を解決し、利用可能なら検出パス、無ければ「MP3/FLAC/OGG/M4A は ffmpeg が必要です。WAV は利用できます」と表示する。環境変数を後から変えた場合の再解決は行わない。
   - 右上に ON ステップ数バッジ（`ON n/16`）を表示する。
2. **素材・スライス欄と波形（`mad-editor-area`）**
   - 音声未読込時は `empty_state`（「音声素材がありません」）を表示する。
   - 波形キャンバス（`mad-waveform-canvas`、192 列・高さ 126px）: 選択スライスの元メディア全体のピーク波形、選択スライス範囲の面、非選択スライスの上下マーカー、選択範囲の境界とフェード位置の目安（フェードイン／アウトの縦線）を描画する。波形クリックでその位置を含むスライス（重なる場合は最短のもの）を選択し、クリック位置を分割候補フレームとして保持する。**フェードハンドルのドラッグ編集やスペクトログラムは持たない。**
   - スライス一覧（`mad-slice-list` / 行 `mad-slice-row`、最大高 188px の内部スクロール）: 各行は ID・名前・`start..end`・適用パラメータ要約・尺を表示し、クリックで選択。削除・分割はインスペクタから行う。
   - スライスインスペクタ（`mad-inspector`）: 数値入力で `start` / `end`（フレーム）、`pitch`（半音、`mad-pitch-input` と ± ボタン）、`stretch`（倍率、`mad-stretch-input` と ± ボタン）、`gain_db`（`mad-gain-input` と ± ボタン）、`fade_in` / `fade_out`（フレーム）を編集し、`reverse` / `normalize` トグル（`mad-slice-reverse` / `mad-slice-normalize`）を切り替える。変更は Enter／Blur またはボタン操作ごとに 1 コマンドとして Undo 対象になる。スライダードラッグや名前編集入力は持たない。
   - インスペクタ下部に「途中で分割」（`mad-slice-split`、波形クリック位置が選択スライス内ならその位置、無ければ中央）と「削除」（`mad-slice-delete`）を配置する。分割は 1 履歴で新しいスライスを作り選択を移す。削除は参照するパッド／ステップを原子的に解除する（§4.3 / §8）。
3. **8 パッド（`mad-pads`）**
   - 2 行 × 4 列、`mad-pad-0` .. `mad-pad-7`（高さ 46px）。各パッドは番号と割り当てられたスライス名または「空」を表示し、割当済みは accent 系の面で示す。
   - 通常クリック: 割り当てスライスを単体試聴（状態変更なし）。空パッドはメッセージのみで状態を変更しない。
   - 修飾キー（Shift+クリック）: 選択中スライスをそのパッドへ割り当てる（Undo 対象）。選択スライスが無ければエラー。UI にパッド解除ボタンは無い（API `mad_assign_pad(pad, None)` で解除可能）。
   - パッドは割当先スライスの削除時に自動で空になる（Undo で復元）。
4. **16 ステップパターン（`mad-pattern`）**
   - `mad-step-0` .. `mad-step-15` のグリッド（8 列 × 2 行、各セル高さ 58px）。各セルは番号、ON/OFF、スライス名（空は「−」）、ON 時はピッチとベロシティを表示する。選択セルは 2px accent 枠、ON セルは accent 面＋`on_accent` 文字。
   - セルクリックで選択ステップを更新し、ON/OFF を切替。ON にする際、スライス未設定なら選択中スライスを割り当てる（無ければエラー）。
   - ステップ編集エディタ（`mad-step-editor`）: スライス選択はチップ一覧（`mad-step-slice-list`、最大高 64px スクロール）＋「クリア」（`mad-step-slice-clear`、クリアで OFF）で、ドロップダウンではない。`pitch`（-24..=24、`mad-step-pitch` と ± ボタン）と `velocity`（1..=127、`mad-step-velocity` と ± ボタン）を編集できる。ステップクリア（`mad-step-clear`）とパターンクリア（`mad-pattern-clear`）を持つ。パッドを直接ステップへ割り当てる専用操作は無い。
   - 選択ステップは保存対象の `selected_step` に反映する。選択スライスは表示用で保存しない。
   - パネル下部に WAV 内蔵デコーダ・Undo/Redo の操作ヒント行を表示する。

### 3.3 UI の同期処理・エラー

- 現状の MVP では、音声デコード、自動スライス、スライス DSP、パターン合成、試聴用レンダリング、WAV 書出、ffmpeg の待機は UI のクリック／コールバック内で同期的に実行する。非同期なのは OS ファイル／保存先ダイアログ（`cx.prompt_for_paths` / `cx.prompt_for_new_path`）の待機だけであり、進行中表示・キャンセル・世代ガード付きの背景ジョブは持たない。大容量音声や長いパターンでは UI が待つことがある（将来課題）。
- 失敗時（未対応形式、ffmpeg 不在、破損入力、パラメータ範囲外、書出失敗等）は状態と履歴を変更せず、理由を `error_card`（ID `mad-panel` 内、danger 面＋エラーラベル、200ms 表示アニメーション・reduced-motion 尊重）に表示する。成功時はメッセージ行を表示する。
- 試聴はオフライン合成したバッファを `BufferBlockSource` として既存の live audition（`ShellState` の実時間出力）へ渡す。MAD 試聴中は通常の編集リフレッシュで音源を差し替えない。MAD 用の常駐ワーカーやリアルタイム DSP スレッドは追加しない。

## 4. データモデルとプロジェクト形式（`daw_settings.mad`）

### 4.1 保存場所

- プロジェクト v2 の `daw_settings` 内に `"mad"` を追加する（封筒の `version` は 2 のまま、フィールド追加のみ）。
- 音声の原本バイト列は既存どおり `kss-document` の非破壊 `MediaStore`（`daw_document.media`）に SHA-256 の 16 進 `MediaId` で保存される。MAD のスライスは `MediaId` を参照し、専用の音声コピーは持たない。
- 取り込んだ音声はタイムラインへトラック／クリップを自動追加しなくても `MediaStore` に登録され、プロジェクト保存時に埋め込み・外部参照の既存規則で永続化される。`source_path` は既存規則でプロジェクト基準の相対パスへ寄せる。

### 4.2 JSON スキーマ

`daw_settings` 内の `sfz_path` / `bit_reduction` / `pattern` / `plugins` など他のフィールドは既存どおりで、以下では `mad` だけを示す。

```json
{
  "daw_settings": {
    "mad": {
      "version": 1,
      "slices": [
        {
          "id": "s1",
          "name": "intro-hit.wav",
          "media_id": "<64 桁の小文字 16 進 SHA-256>",
          "start": 0,
          "end": 24000,
          "pitch": 0,
          "stretch": 1.0,
          "reverse": false,
          "gain_db": 0.0,
          "fade_in": 0,
          "fade_out": 0,
          "normalize": false
        }
      ],
      "pads": ["s1", null, null, null, null, null, null, null],
      "pattern": {
        "bpm": 120.0,
        "selected_step": 0,
        "steps": [
          { "on": true,  "slice": "s1", "pitch": 0, "velocity": 100 },
          { "on": false, "slice": null, "pitch": 0, "velocity": 100 },
          { "on": false, "slice": null, "pitch": 0, "velocity": 100 },
          { "on": false, "slice": null, "pitch": 0, "velocity": 100 },
          { "on": false, "slice": null, "pitch": 0, "velocity": 100 },
          { "on": false, "slice": null, "pitch": 0, "velocity": 100 },
          { "on": false, "slice": null, "pitch": 0, "velocity": 100 },
          { "on": false, "slice": null, "pitch": 0, "velocity": 100 },
          { "on": false, "slice": null, "pitch": 0, "velocity": 100 },
          { "on": false, "slice": null, "pitch": 0, "velocity": 100 },
          { "on": false, "slice": null, "pitch": 0, "velocity": 100 },
          { "on": false, "slice": null, "pitch": 0, "velocity": 100 },
          { "on": false, "slice": null, "pitch": 0, "velocity": 100 },
          { "on": false, "slice": null, "pitch": 0, "velocity": 100 },
          { "on": false, "slice": null, "pitch": 0, "velocity": 100 },
          { "on": false, "slice": null, "pitch": 0, "velocity": 100 }
        ]
      }
    }
  }
}
```

フィールド定義:

| フィールド | 型 | 範囲・規則 |
| :--- | :--- | :--- |
| `version` | 整数 | 必須。`1` のみ受理。未知版はエラー。 |
| `slices` | 配列 | 0 件以上。`id` は重複禁止、`[A-Za-z0-9_-]{1,64}`。順序は一覧表示順。 |
| `slices[].name` | 文字列 | 表示名。空でないこと（最大 200 文字）。 |
| `slices[].media_id` | 文字列 | 既存 `MediaStore` に存在する 64 桁 16 進 `MediaId`。 |
| `slices[].start` / `end` | 非負整数 | 元メディアの **ネイティブサンプルレートでのフレーム位置**。`0 <= start < end`。`MediaRecord.frame_count()` が既知なら `end <= frame_count` を検証する。 |
| `slices[].pitch` | 整数 | 半音。`-24..=24`。 |
| `slices[].stretch` | 数値 | 倍率。有限値、`0.25..=4.0`。`1.0` で無伸縮。 |
| `slices[].reverse` | 真偽値 | 時間・ピッチ処理後の波形を反転。 |
| `slices[].gain_db` | 数値 | 有限値、`-60.0..=24.0`。`-∞` は不可。 |
| `slices[].fade_in` / `fade_out` | 非負整数 | 出力（プロジェクトサンプルレート）フレーム。適用時に長さへクランプ。 |
| `slices[].normalize` | 真偽値 | フェード後のピークを 1.0 に正規化（無音は無変更）。 |
| `pads` | 配列 | 必ず 8 要素。各要素は `null` または既存スライス `id`。 |
| `pattern.bpm` | 数値 | 有限値、`20.0..=400.0`。 |
| `pattern.selected_step` | 任意の整数 | `0..=15`。欠落時は `0`（表示用・履歴対象外）。 |
| `pattern.steps` | 配列 | 必ず 16 要素。各要素は `{on, slice, pitch, velocity}`。 |
| `steps[].on` | 真偽値 | 発音 ON/OFF。 |
| `steps[].slice` | `null` または文字列 | 既存スライス `id`。`on == true` なら非 `null` 必須。 |
| `steps[].pitch` | 整数 | ステップ加算ピッチ（半音）。`-24..=24`。 |
| `steps[].velocity` | 整数 | `1..=127`。 |

### 4.3 互換読込・検証・保存

- **欠落・`null`:** `daw_settings.mad` が無い、または `null` の v2 設定オブジェクトは、空の MAD 状態（`version: 1`、スライス 0、パッド 8 個すべて `null`、BPM 120.0、16 ステップすべて `on: false`、`slice: null`、`pitch: 0`、`velocity: 100`）として読み込む。警告は出さない。ただし v1 プロジェクトや設定スロット自体が無い／`null` の場合は、現在の MAD 状態を保持する。旧 `retro_settings.mad` も互換読込し、両方に存在して内容が異なる場合は `daw_settings` を優先して警告を返す。
- **検証:** 型・範囲・ID 重複・`media_id` の存在・`end <= frame_count`・パッド/ステップ参照の整合を、現在の編集へ適用する前にすべて検証する。1 件でも不正ならプロジェクト読込全体を失敗させ、現在の編集を保持する（既存 `project.rs` の検証方針と同じ）。`selected_step` は欠落時 0、範囲外はエラー。保存時は常に `selected_step` を書き出す（`selected_slice` は保存しない）。
- **参照削除:** スライス削除コマンドは、そのスライスを参照するパッドを `null` に、ステップの `slice` を `null` にし、そのステップが `on` なら `on: false` へ同時に変更する。1 つの Undo で元の参照ごと復元する。
- **保存:** `daw_settings_value` に `"mad"` を追加し、`slices`・`pads`・`pattern` を上記スキーマで書き出す。`selected_step` も保存する。読み込みで構築した MAD 状態は履歴を空にする。未保存判定は既存の v2 JSON 指紋で `mad` の変更も自動検出される。プロジェクトを開くだけでは圧縮メディアを再デコードせず、実際のスライス描画・波形表示時にデコードする。
- **メディア:** 埋め込み／外部参照、SHA-256 検証、相対パス化は既存 `MediaStore` の規則をそのまま使う。MAD 専用の削除・上書き API は追加しない。スライスをすべて削除しても `MediaStore` の原本は保持する（Undo と再編集のため）。

## 5. 音声処理パイプラインと決定論的 DSP

すべての処理はプロジェクトのサンプルレート（`daw_document` のテンポマップのサンプルレート、既定 48 kHz）で行い、入力を f32、位置計算を f64 で行う。乱数・現在時刻・環境依存の探索を使わず、同じ入力バイト列＋同じパラメータ＋同じプロジェクトサンプルレートから **同じ出力サンプル列** を得る（同一プラットフォーム・同一ビルド。ffmpeg でデコードした非 WAV を除く。§9）。

### 5.1 デコードとチャンネル

- WAV は `kss-engine::decode_wav` の内蔵デコーダでデコードする（PCM 8/16/24/32-bit、IEEE float 32/64-bit、WAVE_FORMAT_EXTENSIBLE）。実装入口は `kss_engine::decode_audio_bytes_with_hint`（`decode_audio_bytes` / `decode_audio_path` も提供）。
- 圧縮形式は署名判定（`sniff_source_format`）の後、任意の ffmpeg で WAV へデコードし、その WAV を内蔵デコーダで読む（§9）。
- チャンネル変換（`stereoize`）: モノラルは L/R へ複製、ステレオはそのまま、3 チャンネル以上は全チャンネル平均のモノラルを作り L/R へ複製する。
- サンプルレート変換は線形補間リサンプラ（`kss_engine::mad_dsp::resample_linear`、目標 SR 指定）を `step = source_sample_rate / project_sample_rate` で用いる。出力長は空入力を除き `max(1, round(frames * project_sample_rate / source_sample_rate))`。

### 5.2 スライス 1 件のレンダリング順序

入力: 元メディアのデコード済みネイティブ PCM、`MadSlice`、プロジェクトサンプルレート。  
`start` / `end` はデコード直後のネイティブサンプルフレーム（チャンネル変換・サンプレート変換前）。

1. **抽出:** `[start, end)` をネイティブ PCM から取り出す（`end <= frames` を検証）。フレーム数 `L0 = end - start`。
2. **ステレオ化＋プロジェクト SR 化:** 上記チャンネル変換と線形補間リサンプルを行い、長さ `L` のステレオバッファ `x` を得る。
3. **ピッチ／ストレッチ:**
   - `r = 2^(pitch / 12)`。
   - `pitch == 0 && stretch == 1.0` なら `z = x`（バイパス）。
   - それ以外は、まず `y = varispeed(x, ratio = r)` で **varispeed** する（線形補間、出力長 `max(1, round(L / r))`、ピッチを `r` 倍にし長さを `1/r` にする）。次に目標長 `M = max(1, round(L * stretch))` に対し `factor = M / len(y)` を求め、`z = time_stretch(y, factor)` を行う（内部で `out_frames = max(1, round(len(y) * factor))` を固定 OLA で生成）。
   - これにより `stretch` は最終的な長さ倍率、`pitch` は高さの倍率になる。
4. **リバース:** `reverse == true` なら `z` のフレーム順を反転する。
5. **フェード:** `fade_in` / `fade_out` は `z` の出力フレーム数。`fade_in` は先頭から線形 `0 → 1`、`fade_out` は末尾の `fade_out` フレームで線形 `1 → 0` を掛ける。フェード長はそれぞれ `len(z)` にクランプし、両者が重なる場合は両ランプの積を掛ける。
6. **正規化:** `normalize == true` なら全チャンネルの絶対値最大 `peak` を求め、`peak > 0` のとき `z /= peak` とする。無音（`peak == 0`）は無変更。
7. **ゲイン:** `gain = 10^(gain_db / 20)` を全サンプルへ掛ける。ゲインは正規化の後に適用する。クリップはせず f32 のまま返す（WAV 書出時の PCM16 量子化で `[-1, 1]` にクランプする）。

### 5.3 線形補間リサンプラ（varispeed／SR 変換で共用）

`kss_engine::mad_dsp` の内部では入力を `x[0..Len)`、読み取りステップを `step > 0`、出力フレーム数を `N` とする。`resample_linear(input, target_sr)` は `step = source_sr / target_sr`、`N = max(1, round(Len * target_sr / source_sr))` で同じ補間を使い、`varispeed(input, ratio)` は `step = ratio`、`N = max(1, round(Len / ratio))` を使う。

```text
for n in 0..N:
    t = (n as f64) * step
    i = floor(t) as i64
    f = t - floor(t)
    x0 = (0 <= i < Len) ? x[i] : 0.0
    x1 = (0 <= i + 1 < Len) ? x[i + 1] : 0.0
    y[n] = (1.0 - f) * x0 + f * x1        // チャンネルごとに同じ i, f
```

- 範囲外はゼロで補間する。フィルタ（アンチエイリアス）は持たない（MVP の割り切り）。
- `step = r` で varispeed、`step = 1.0` / `ratio = 1.0` は恒等になる（空入力は空のまま）。
- 半音指定の `pitch_shift(input, semitones)` は公開ヘルパーとしても存在する（varispeed → 元長へ OLA）。スライス描画では `pitch` と `stretch` を同時に扱うため `varispeed` → `time_stretch` を直接組み合わせる。

### 5.4 固定 OLA タイムストレッチ

適応探索・相互相関・位相推定を行わない **固定 OLA** とする（実装は `kss_engine::mad_dsp::time_stretch` / `ola_stretch_to`）。入力 `x[0..Len)`、出力長 `M = max(1, round(Len * factor))`、倍率 `factor = M / Len`。

- 定数: フレーム長 `N_FRAME = 1024`、合成ホップ `HOP = 256`（75% オーバーラップ）。`kss_engine::mad_dsp` は `OLA_FRAME = 1024` / `OLA_HOP = 256` も公開する。
- 窓関数（シフト付き Hann、両端が非ゼロ）:
  `w[n] = 0.5 - 0.5 * cos(2π * (n + 0.5) / N_FRAME)`（`n = 0..N_FRAME`）。
- 出力バッファ `out[0..M]` と重み `wsum[0..M]` をゼロ初期化し、フレーム番号 `m = 0, 1, ...` で `synth_start = m * HOP` が `M` 未満の間繰り返す。
  - `analyze_start = round((synth_start as f64) / factor)`（`factor` は `M / Len`）。
  - `n = 0..min(N_FRAME, M - synth_start)` で `s = synth_start + n`、`a = analyze_start + n` を求め、`0 <= a < Len` なら `out[s] += w[n] * x[a]`、`wsum[s] += w[n]`。
- 最後に各サンプル `s` について、`wsum[s] > 0` なら `out[s] /= wsum[s]`、それ以外は `0.0` とする（直流ゲインを 1 に保つ正規化）。
- `factor` の有効範囲は `0.0625..=16.0`（`stretch` 0.25..4.0 と ±24 半音の組み合わせ）。`factor == 1.0` は入力をそのまま複製する。出力長は常に指定した計算長 `M` に一致する。
- 品質特性: 固定 OLA は位相整合をしないため、周期性の強い音ではうなり・太い過渡になることがある。MVP は決定論性と実装単純性を優先し、WSOLA／位相ボコーダは将来の改善とする（[ADR-0012](decisions/0012-mad-audio-support.md) Open Questions）。

### 5.5 決定論性の契約

- 乱数、システム時刻、並列加算順序の非決定性、CPU 依存の近似命令への依存を持たない。和は昇順 1 スレッドで行う。パターン合成は f32 の加算を `step_index` → `loop_index` → フレームの固定順序で行う。
- スライス描画結果をプロジェクトへ保存するキャッシュや永続キャッシュは持たない。パターン 1 回のレンダリング内では、同じ `MediaId` のデコード済み PCM をローカルの `HashMap` にキャッシュする（反復順序には依存しない）。UI の波形ピークは `(MediaId, columns)` をキーにメモリ内キャッシュし、プロジェクトには保存しない。
- WAV 入力では同じプロジェクト＋同じパラメータから **バイト一致する WAV 書出** が得られることをテストで確認する。圧縮入力は ffmpeg のデコード結果に依存する（§9）。

## 6. サイレンス自動スライス

選択中メディア（デコード済みネイティブ PCM）を解析し、無音でない区間をスライスとして一括追加する。解析は全チャンネル平均のモノラルで行い、結果フレームは **ネイティブサンプルレートのフレーム** で返す。実装は `kss_mad::audio::detect_silent_ranges`（`kss_engine::mad_dsp::detect_slices` はフレーム単位の別ヘルパー）。

既定パラメータ（`SilenceDetectParams::default()`）:

| パラメータ | 既定 | 範囲 |
| :--- | :--- | :--- |
| `window_ms` | 20 ms | 1..=200 ms |
| `hop_ms` | 10 ms | 1..=`window_ms` ms |
| `threshold_db` | -45 dBFS | -90..=-10 dBFS |
| `min_silence_ms` | 150 ms | 0..=10,000 ms |
| `pad_ms` | 20 ms | 0..=1,000 ms |
| `min_slice_ms` | 100 ms | 1..=10,000 ms |

アルゴリズム（同値なら同結果）:

1. フレーム長 `W = max(1, round(window_ms * sr / 1000))`、ホップ `H = max(1, round(hop_ms * sr / 1000))` を求める。
2. `k = 0, 1, ...` で窓 `[k*H, min(k*H + W, frames))` の RMS を計算する（範囲は実サンプル、末尾は短縮）。閾値は線形 `thresh = 10^(threshold_db / 20)`。
3. `rms <= thresh` を無音窓、それ以外を有音窓とし、有音窓の連続区間を候補区間 `[start_window_time, end_window_time]` にする。
4. 無音ギャップが `min_silence_ms` 未満なら前後の有音区間を連結する（短い無音は切り離さない）。
5. 各区間を `pad_frames = round(pad_ms * sr / 1000)` だけ前後へ拡張し、`[0, frames)` にクランプする。重なる／接する区間は結合する。
6. 長さが `min_slice_ms` 未満の区間を除外する。
7. 有音窓が無い（全区間無音）場合、検出結果は空になり、`MadState::auto_slice_media` は状態・履歴を変更せず明示エラー（「no non-silent ranges found for auto slice」）を返す。UI は `error_card` に表示する。無音が無い場合は全区間 `[0, frames)` を 1 スライスにする。

適用:

- UI の「自動スライス」は `mad_auto_slice(-45.0, 100.0)` を呼び、閾値と最小スライス長だけを上書きして他の既定値（`window_ms=20`, `hop_ms=10`, `min_silence_ms=150`, `pad_ms=20`）を使う。API（`auto_slice_mad_media` / `mad_source_ranges_with_params`）では `SilenceDetectParams` 全体を指定でき、範囲は `validate()` で検証される。
- 結果は 1 つの `auto_slice` 操作で新しいスライス群として追加する（`pitch: 0`, `stretch: 1.0`, `reverse: false`, `gain_db: 0.0`, `fade_in: 0`, `fade_out: 0`, `normalize: false`）。名前は元メディア名＋連番（例: `intro-hit.wav #1`）。UI は追加後に先頭の新スライスを選択する。
- 既存スライスは削除しない。Undo 1 回で追加分がすべて消える。ID は既存と重複しない `s<N>`。範囲は §5.2 の抽出検証を満たす。
- 検出範囲だけを返す読み取り専用 API（`mad_source_ranges` / `mad_source_ranges_with_params`）はあるが、**UI に適用前プレビューは未接続**。適用は即座にスライス一覧を更新する。

## 7. 8 パッド、16 ステップパターン、WAV 書出

### 7.1 パッド

- 8 個（index `0..8`）。各パッドは `Option<SliceId>` を持ち、プロジェクトへ保存する。
- 通常クリックは割り当てスライスを §5.2 でレンダリングして単体試聴する（パターンや履歴は変更しない）。空パッドはメッセージのみで状態を変更しない。
- 割当変更は `assign_pad` 操作（Undo 対象）で行う。UI は Shift+クリックで選択中スライスを割り当てる。解除は API `mad_assign_pad(pad, None)` で可能だが、現状 UI に解除ボタンは無い。スライス削除時は該当パッドを `null` にする。

### 7.2 16 ステップパターン

- 16 ステップは 16 分音符 × 1 小節（`PATTERN_STEPS = 16`）。BPM は `pattern.bpm`。
  - `PATTERN_STEPS` は既存 Retro パターンの定数で、MAD 側は `MAD_PATTERN_STEPS = 16` を公開する。
- 1 ステップ長（プロジェクト SR）: `step_frames = max(1, round(sample_rate * 60.0 / bpm / 4.0))`。1 ループ長: `loop_frames = step_frames * 16`。
- 各ステップ `{on, slice, pitch, velocity}`:
  - `on == false` は発音しない。
  - `on == true` は `slice` を解決し、実効ピッチ `effective_pitch = clamp(slice.pitch + step.pitch, -24, 24)` でスライスを §5.2 に従ってレンダリングする（スライスのその他パラメータ：`stretch` / `reverse` / `gain_db` / `fade_in` / `fade_out` / `normalize` はそのまま適用）。
  - 振幅に `velocity / 127.0` を掛ける。
  - トリガー位置は `loop_index * loop_frames + step_index * step_frames`。スライスの残響／長いスライスは次のステップ・次ループへ自然に重なり、加算合成する。
- パターンはモノフォニック指定（1 ステップ 1 スライス）だが、末尾が次ステップへ重なるポリフォニックな加算は許容する。ミックスは f32 で加算し、WAV 書出時に PCM16 へクランプ量子化する（内部正規化はしない）。
- 試聴は `mad_preview` が選択中スライス（あれば）またはパターン 1 ループをオフライン合成して既存 live audition へ渡し、`mad_preview_pattern(loops)` API もパターンを指定ループ試聴できる。停止（`mad_stop_preview` / `mad_stop`）は既存出力の停止経路を使う。試聴は状態・履歴を変更しない。UI ツールバーは `mad_preview` を呼ぶ単一ボタンで、パターン専用ボタンは持たない。

### 7.3 WAV 書出

- 入力: 現在の `MadState` のパターン、ループ回数 `loops`（`1..=64`、既定 1）、出力パス（`.wav`）。
- 出力長: `loops * loop_frames` フレーム（ちょうど。末尾を超えるスライスの残響は切り捨てる）。
- 形式: プロジェクトサンプルレート、ステレオ 2ch、PCM16/WAV（既存 `encode_wav_pcm16` と互換）。量子化は既存の `quantize_pcm16`（`[-1,1]` クランプ、四捨五入）と同じ。
- 書込は既存 `write_wav_file_pcm16` の原子的書込（同一ディレクトリの一時ファイル＋rename）を使い、失敗時に既存ファイルを壊さない。空パターンでも無音 WAV として書き出せる。
- 合成・書出は決定論的で、WAV 入力のみなら同一状態からバイト一致する WAV が得られる。
- API は `DawState::mad_export_wav(&self, loops: u32, path: &Path) -> Result<()>`（シェル `ShellState::mad_export_wav(&mut self, loops, path) -> Result<String>` は完了メッセージを返す）。UI は既存の `cx.prompt_for_new_path` 保存ダイアログを使い、ループ回数入力は `mad-export-loops`。

## 8. Undo / Redo とコマンド

MAD の編集はすべて `MadState` 内のスナップショット履歴で管理する（[ADR-0005](decisions/0005-non-destructive-media-time-tempo-command-undo.md)）。履歴は最大 128 件（`MAD_HISTORY_LIMIT`）、新規編集で Redo を破棄し、プロジェクト読込で初期化する。状態が変わらない操作（同値更新など）は履歴を積まない。

`MadState` / `DawState` の編集 API と履歴対象:

| 操作 / API | 内容 | Undo/Redo |
| :--- | :--- | :--- |
| `mad_import_audio_file` / `mad_import_audio_bytes` | デコード検証→非破壊 `MediaStore` 登録→全区間スライス追加 | スライス追加は対象。`MediaStore` 登録は append-only で Undo しない |
| `mad_add_slice` / `add_mad_slice` | スライス追加（ID 重複・値域・メディア参照を検証） | 対象 |
| `mad_update_slice` / `update_mad_slice` | 名前・`start`/`end`・`pitch`/`stretch`/`reverse`/`gain_db`/`fade_in`/`fade_out`/`normalize` の部分更新 | 対象 |
| `mad_delete_slice` / `delete_mad_slice` | スライス削除＋参照パッド/ステップの原子的解除 | 対象 |
| `mad_split_slice` / `split_mad_slice` | フレーム位置で 2 スライスへ分割（後半へ新 ID、名前は `#2` 付き） | 対象 |
| `mad_auto_slice` / `auto_slice_mad_media` / `auto_slice_mad_ranges` | サイレンス自動スライスの一括追加 | 対象 |
| `mad_assign_pad` / `assign_mad_pad` | パッド割当／解除（`None`） | 対象 |
| `mad_toggle_step` / `toggle_mad_step` | ステップ ON/OFF 切替（ON 時に必要なら選択スライスを割当） | 対象 |
| `mad_update_step` / `update_mad_step`、`mad_set_step_slice` / `pitch` / `velocity` / `on` | ステップの各フィールド更新（スライスをクリアすると OFF） | 対象 |
| `mad_set_bpm` / `set_mad_bpm` | `pattern.bpm` 設定（20..=400、有限値） | 対象 |
| `mad_clear_pattern` / `clear_mad_pattern` | 全ステップ OFF（スライス参照は保持可） | 対象 |
| `mad_undo` / `mad_redo` | 履歴操作。変更があれば `true` | — |
| `mad_select_slice` / `mad_select_step` | 選択スライス／選択ステップ | 対象外（`selected_step` のみ保存） |
| `mad_preview_slice` / `mad_preview_pattern` / `mad_preview` / `mad_stop_preview` | 試聴・停止 | 対象外 |
| `mad_export_wav` | WAV 書出 | 対象外 |

- 失敗した操作（検証エラー、ffmpeg 不在、ファイル不在、デコード失敗、書出失敗等）は履歴に積まず、状態を変更しない。
- スライス削除の Undo は削除前のスライスと、それに依存して解除されたパッド／ステップの参照を完全に復元する。
- `mad.undo` / `mad.redo` は MAD パネルにフォーカスがあるときの `Ctrl+Z` / `Ctrl+Shift+Z` と、UI ボタンから呼ばれる。DAW 全体の `daw.undo` / `daw.redo` とは別系統だが、同じ `DawState` 内でエラーを `last_error` に記録する。
- **マニフェスト／シェルコマンド:** `DAW_EDITOR_MANIFEST` には `mad.import_audio` / `mad.auto_slice` / `mad.add_slice` / `mad.update_slice` / `mad.delete_slice` / `mad.assign_pad` / `mad.select_slice` / `mad.select_step` / `mad.pattern_toggle` / `mad.pattern_set_slice` / `mad.pattern_set_pitch` / `mad.pattern_set_velocity` / `mad.pattern_set_bpm` / `mad.pattern_clear` / `mad.preview` / `mad.stop` / `mad.export_wav` / `mad.undo`（表示ショートカット `ctrl+z`） / `mad.redo`（`ctrl+shift+z`）が登録される。`mad.split_slice` はマニフェストコマンドではなく UI から API を直接呼ぶ。`ShellState::execute_command` が引数なしで実行できるのは `mad.undo` / `mad.redo` / `mad.auto_slice` / `mad.pattern_toggle` / `mad.pattern_clear` / `mad.preview` / `mad.stop` で、対象や引数が必要なコマンドは UI から `ShellState` / `DawState` API を呼ぶ。

## 9. 外部形式と任意の ffmpeg

### 9.1 方針

- **WAV は組込み**（`kss-engine::decode_wav` / `encode_wav_pcm16`）。外部ツール無しで読込・編集・試聴・書出が完結する。
- **MP3 / FLAC / OGG / M4A は任意の外部 ffmpeg がある場合のみ対応する。** ffmpeg はリポジトリにも配布アーカイブにも同梱せず、アプリがダウンロード・自動取得することもない。利用者が別途インストールしたものを実行する（[ADR-0006](decisions/0006-licensing.md)、[ADR-0010](decisions/0010-distribution-and-sfizz-bundling.md) の方針と整合）。
- 対応拡張子／形式は上記 4 種に限定し、拡張子だけに依存せず先頭バイトのシグネチャも確認する（`sniff_source_format`: WAV は `RIFF....WAVE`、FLAC は `fLaC`、Ogg は `OggS`、M4A は `ftyp`、MP3 は `ID3` または MPEG フレーム同期）。WAV 以外の未対応・破損形式は `EngineError::UnsupportedFormat` の明示エラーにする。

### 9.2 検出と実行

- 解決順: 環境変数 `KSS_FFMPEG`（ファイルパス）→ `PATH` 上の `ffmpeg`（Windows は `ffmpeg.exe`）。`KSS_FFMPEG` が設定されて空・不正（ファイルでない）なら `PATH` へフォールバックせず `EngineError::FfmpegUnavailable` の明示エラーにする（ADR-0009 の明示指定の扱いと同じ）。`resolve_ffmpeg()` は UI 状態表示用に `Option<PathBuf>` を返し、不正な `KSS_FFMPEG` では `None` になる。実際のデコードは内部でエラーを保持したまま解決し、空・不正なら明示エラーを返す。
- 実行は `std::process::Command` でシェルを介さず引数配列を渡す。入力を標準入力、出力 WAV を標準出力へ得る:
  `ffmpeg -v error -nostdin -i pipe:0 -map 0:a:0 -vn -sn -dn -f wav -c:a pcm_f32le pipe:1`
  標準入力への書き込みはパイプ詰まりを避けるため別スレッドで行い、終了を待って出力を受け取る。
- ffmpeg 不在・起動失敗は `FfmpegUnavailable` / `FfmpegFailed`、ffmpeg 非ゼロ終了は「`ffmpeg` でデコードできません: <stderr 要約（最大 512 文字）>」の `FfmpegFailed`、出力が WAV として読めない場合は `DecodeFailed` の明示エラーにし、状態を変更しない。出力 WAV は内蔵デコーダで読み、メタデータ（サンプルレート・チャンネル・フレーム数）を得る。
- 読込時は ffmpeg のデコード結果でメタデータと非空を検証してから `MediaStore` へ原本バイト列（圧縮バイト列そのまま）を登録する。プロジェクト保存時は原本バイト列を埋め込む（既存の `data_base64`）。デコード済み PCM は保存せず、再生・波形表示時に再度デコードする（メモリキャッシュ可）。
- プロジェクトを開くだけで圧縮メディアを再デコードしない（保存済みメタデータで検証する）。実際のスライス レンダリング時・波形表示時に ffmpeg が必要で、不在ならその操作だけを明示エラーにし、プロジェクトの編集状態は保持する。
- **決定論性の注意:** WAV 経路は完全に決定論的。MP3/FLAC/OGG/M4A は ffmpeg のバージョン・ビルドによりデコード PCM がわずかに異なり得るため、同一 ffmpeg でのみバイト一致を保証する。UI／ドキュメントにこの制約を明記する。

## 10. API 設計（実装契約）

### 10.1 `kss-engine::mad_dsp`（GPUI 非依存 DSP・デコード）

実装は `crates/kss-engine/src/mad_dsp.rs` に置き、`kss-engine` の公開 re-export と `EngineError` 拡張を使う。専用の `ffmpeg` モジュールや `PatternRenderSpec` 相当の engine 側 DTO は持たず、パターン合成は `kss-mad` 側が担う。

```rust
pub const OLA_FRAME: usize = 1024;
pub const OLA_HOP: usize = 256;

pub enum SourceFormat { Wav, Mp3, Flac, Ogg, M4a }

pub fn sniff_source_format(bytes: &[u8], name: &str) -> Result<SourceFormat>;
pub fn resolve_ffmpeg() -> Option<PathBuf>; // KSS_FFMPEG -> PATH（不正な KSS_FFMPEG は None）
pub fn decode_audio_bytes(bytes: &[u8]) -> Result<AudioBuffer>;
pub fn decode_audio_bytes_with_hint(bytes: &[u8], hint: &str) -> Result<AudioBuffer>;
pub fn decode_audio_path(path: &Path) -> Result<AudioBuffer>;

pub fn extract_slice<S, E>(src: &AudioBuffer, start: S, end: E, reverse: bool) -> Result<AudioBuffer>;
pub fn resample_linear<R>(input: &AudioBuffer, target_sample_rate: R) -> Result<AudioBuffer>;
pub fn varispeed<R>(input: &AudioBuffer, ratio: R) -> Result<AudioBuffer>;
pub fn time_stretch<F>(input: &AudioBuffer, factor: F) -> Result<AudioBuffer>;
pub fn pitch_shift<S>(input: &AudioBuffer, semitones: S) -> Result<AudioBuffer>;
pub fn apply_processing<G, F1, F2>(input: &AudioBuffer, gain_db: G, fade_in: F1, fade_out: F2, normalize: bool) -> Result<AudioBuffer>;
pub fn detect_slices<T, M>(source: &AudioBuffer, threshold_db: T, min_frames: M) -> Vec<(usize, usize)>;
```

- `decode_audio_bytes_with_hint` が WAV を内蔵デコーダ、MP3/FLAC/OGG/M4A を署名判定後に任意 ffmpeg でデコードする実入口。`kss_mad::audio::decode_media_bytes` は WAV 専用の補助で UI 経路では使わない。
- `kss_engine::EngineError` に `DecodeFailed(String)` / `UnsupportedFormat(String)` / `FfmpegUnavailable(String)` / `FfmpegFailed(String)` を追加する。`resolve_ffmpeg()` は UI 表示用で、`decode_audio_*` は不正な `KSS_FFMPEG` を `FfmpegUnavailable` として返す。
- `extract_slice` の `reverse` 引数は抽出補助用で、スライス描画では `false` として抽出後に `reverse_frames` で反転する。

### 10.2 `kss-mad`（モデル・状態・永続化・レンダリング）と `kss-container-daw::mad`

`kss-mad` がヘッドレスの正本で、`DawState` が `MadState` を所有する（`daw.mad()` / `daw.mad_mut()` で参照）。`kss-container-daw::mad` は re-export と `DawState` 窓口を提供する。

```rust
// kss-mad
pub const MAD_PADS: usize = 8;
pub const MAD_PATTERN_STEPS: usize = 16;
pub const MAD_HISTORY_LIMIT: usize = 128;
pub const MAD_MAX_LOOPS: u32 = 64;
pub const MAD_SCHEMA_VERSION: u64 = 1;
pub const OLA_FACTOR_MIN: f64 = 0.0625;
pub const OLA_FACTOR_MAX: f64 = 16.0;

pub struct SliceId(pub String); // 別名 AudioSliceId
pub struct MadSlice { /* id, name, media_id, start, end, pitch, stretch, reverse, gain_db, fade_in, fade_out, normalize */ } // 別名 AudioSlice
pub struct MadSliceUpdate { /* name, start, end, pitch, stretch, reverse, gain_db, fade_in, fade_out, normalize: Option<...> */ }
pub struct MadStep { pub on: bool, pub slice: Option<SliceId>, pub pitch: i8, pub velocity: u8 }
pub struct MadStepUpdate { pub on: Option<bool>, pub slice: Option<Option<SliceId>>, pub pitch: Option<i8>, pub velocity: Option<u8> }
pub struct MadPattern { pub bpm: f64, pub selected_step: usize, pub steps: [MadStep; MAD_PATTERN_STEPS] }
pub struct MadState { pub slices: Vec<MadSlice>, pub pads: [Option<SliceId>; MAD_PADS], pub pattern: MadPattern, pub selected_slice: Option<SliceId>, /* private undo/redo stacks */ }
pub struct SilenceDetectParams { /* window_ms, hop_ms, threshold_db, min_silence_ms, pad_ms, min_slice_ms */ }
pub struct FrameRange { pub start: u64, pub end: u64 }

// kss-mad::render
pub fn render_slice_source(source: &AudioBuffer, slice: &MadSlice, project_sample_rate: u32) -> Result<AudioBuffer>;
pub fn render_slice(state: &MadState, store: &MediaStore, id: &SliceId, project_sample_rate: u32) -> Result<AudioBuffer>;
pub fn render_pattern(state: &MadState, store: &MediaStore, repeats: u32, project_sample_rate: u32) -> Result<AudioBuffer>;
pub fn export_pattern_wav(state: &MadState, store: &MediaStore, path: &Path, repeats: u32, project_sample_rate: u32) -> Result<()>;

// kss-mad::project
pub fn mad_to_json(state: &MadState) -> serde_json::Value;
pub fn mad_from_json(value: &serde_json::Value, media: &MediaStore) -> Result<MadState>;
pub fn mad_to_json_string(state: &MadState) -> Result<String>;
pub fn mad_from_json_str(json: &str, media: &MediaStore) -> Result<MadState>;

// kss-container-daw::mad
impl DawState {
    pub fn mad(&self) -> &MadState;
    pub fn mad_mut(&mut self) -> &mut MadState;
    pub fn mad_import_audio_file(&mut self, path: &Path) -> Result<SliceId>;
    pub fn mad_import_audio_bytes(&mut self, name: &str, bytes: Vec<u8>, source_path: Option<String>) -> Result<SliceId>;
    pub fn mad_add_slice(&mut self, slice: MadSlice) -> Result<()>;
    pub fn mad_update_slice(&mut self, id: &SliceId, update: MadSliceUpdate) -> Result<()>;
    pub fn mad_delete_slice(&mut self, id: &SliceId) -> Result<()>;
    pub fn mad_split_slice(&mut self, id: &SliceId, at: u64) -> Result<SliceId>;
    pub fn mad_auto_slice(&mut self, threshold_db: f64, min_ms: f64) -> Result<Vec<SliceId>>;
    pub fn auto_slice_mad_media(&mut self, media_id: MediaId, params: SilenceDetectParams) -> Result<Vec<SliceId>>;
    pub fn auto_slice_mad_ranges(&mut self, media_id: MediaId, ranges: &[FrameRange]) -> Result<Vec<SliceId>>;
    pub fn mad_assign_pad(&mut self, pad: usize, slice: Option<SliceId>) -> Result<()>;
    pub fn mad_toggle_step(&mut self, step: usize, selected_slice: Option<SliceId>) -> Result<()>;
    pub fn mad_update_step(&mut self, step: usize, update: MadStepUpdate) -> Result<()>;
    pub fn mad_set_step_slice(&mut self, step: usize, slice: Option<SliceId>) -> Result<()>;
    pub fn mad_set_step_pitch(&mut self, step: usize, pitch: i8) -> Result<()>;
    pub fn mad_set_step_velocity(&mut self, step: usize, velocity: u8) -> Result<()>;
    pub fn mad_set_step_on(&mut self, step: usize, on: bool) -> Result<()>;
    pub fn mad_clear_pattern(&mut self) -> Result<()>;
    pub fn mad_set_bpm(&mut self, bpm: f64) -> Result<()>;
    pub fn mad_select_slice(&mut self, slice: Option<SliceId>) -> Result<()>;
    pub fn mad_select_step(&mut self, step: usize) -> Result<()>;
    pub fn mad_undo(&mut self) -> bool;
    pub fn mad_redo(&mut self) -> bool;
    pub fn mad_can_undo(&self) -> bool;
    pub fn mad_can_redo(&self) -> bool;
    pub fn mad_render_slice(&self, id: &SliceId) -> Result<AudioBuffer>;
    pub fn mad_render_pattern(&self, loops: u32) -> Result<AudioBuffer>;
    pub fn mad_export_wav(&self, loops: u32, path: &Path) -> Result<()>;
    pub fn mad_source_peaks(&self, media_id: MediaId, columns: usize) -> Result<Vec<MadPeak>>;
    pub fn mad_source_ranges(&self, media_id: MediaId, threshold_db: f64, min_ms: f64) -> Result<Vec<FrameRange>>;
    pub fn mad_source_ranges_with_params(&self, media_id: MediaId, params: &SilenceDetectParams) -> Result<Vec<FrameRange>>;
    pub fn mad_to_json(&self) -> serde_json::Value;
    pub fn mad_restore_from_json(&mut self, value: &serde_json::Value) -> Result<()>;
    pub fn mad_restore_from_json_str(&mut self, json: &str) -> Result<()>;
    pub fn replace_mad_state(&mut self, mad: MadState) -> Result<()>;
}
```

- 公開名は仕様上の別名（`import_mad_audio_*` / `add_mad_slice` 等）も用意するが、実装では `mad_*` 名を主に使い、テストも両系統を確認する。`MadError` は `InvalidInput` / `DuplicateId` / `SliceNotFound` / `MediaNotFound` / `NothingToUndo` / `NothingToRedo` / `Engine` / `Core` を持つ。
- `MadState` の `PartialEq` は `slices` / `pads` / `pattern` / `selected_slice` を比較し、履歴は含まない。スナップショット履歴は `slices` / `pads` / `bpm` / `steps` を持ち、Undo 後に削除済みの選択スライスは `None` に補正する。
- 既存 `DawState` の `Result<T> = Result<T, String>` に合わせ、`kss-container-daw::mad` の窓口は検証・デコード・書出エラーを表示可能な文字列で返して `last_error` にも保存する。`kss-mad` 自体は型付き `MadError` を返す。
- `mad_render_slice` / `mad_render_pattern` / `mad_export_wav` / `mad_source_peaks` / `mad_source_ranges*` は論理状態を変更しない。プロジェクト読込時は検証済み `MadState` を `replace_mad_state` で適用し、失敗時は既存 MAD 状態を保持する。
- `kss-mad` と `kss-container-daw::mad` は既存の Retro パターン（`daw_settings.pattern`）とは別物として共存し、互いに自動移行しない。

### 10.3 コンテナ契約・シェル API

`kss-container-api`:

- `DAW_EDITOR_MANIFEST.panels` に `PanelContribution { panel_id: "daw-mad", title: "音MAD", slot: PanelSlot::Center }` を追加。
- `DAW_EDITOR_MANIFEST.commands` に §8 の `mad.*` コマンド（`mad.undo` / `mad.redo` に表示用ショートカット `ctrl+z` / `ctrl+shift+z`）を追加。`MAD_PANEL_ID` 定数は追加していない。

`kss-app`（`ui.rs` / `mad_ui.rs` / `main.rs`）:

- `PanelKind::Mad` と `MadPanel`（`mad-panel`、`kss-app::mad_ui`）を追加し、`panel_kind` / `make_panel` / タブ順ソート（`daw-mad` は 4）に写像する。`Score` プロファイルでは生成されない。
- `ShellState` に MAD の窓口メソッド群（`mad_state` / `mad_state_mut` / `mad_import_audio_file` / `mad_import_audio_bytes` / `mad_auto_slice` / `mad_add_slice` / ... / `mad_preview*` / `mad_export_wav` / `mad_peaks` / `mad_source_ranges*`）を追加する。UI 側の表示状態（メッセージ・エラー・波形ピークキャッシュ・波形クリック位置・ffmpeg パス）は `MadPanel` が保持し、`ShellState` に `MadUiState` 構造体は持たない。
- `mad.import_audio`: `cx.prompt_for_paths` の結果を `mad_import_audio_file` へ渡す。`mad.export_wav`: ループ回数入力と `cx.prompt_for_new_path` の保存先を使って `mad_export_wav` を呼ぶ。試聴は `ShellState` の `OutputSourceKind::Mad` と `BufferBlockSource` 経由で既存実出力へ接続し、通常の編集リフレッシュでは差し替えない。`ShellState::execute_command` は §8 の引数なしコマンドのみ実行し、それ以外は UI から引数付きで API を呼ぶ。
- 現状、変換・合成・書出は UI イベント／コールバック内の同期実行で、`cx.notify()` は処理後に呼ぶ。失敗時は `error_card` 表示のみで状態・履歴を変更しない。プロファイル切替・終了時の進行中ジョブガード（世代番号）は、進行中ジョブ自体が無いため持たない。

## 11. 検証計画（実装済み範囲と手動確認）

T51 で実装し、次の自動テスト・スモークと手動チェックリストを用意しています（詳細な手順は [手動検証チェックリスト](manual-checklist.md) の音MAD 節）。

- **DSP 単体（`crates/kss-engine/src/mad_dsp.rs` のテスト）:** `resample_linear` の恒等性・補間・SR 変換、`varispeed` の長さと決定性、固定 OLA の長さ・非無音・決定性、`pitch_shift` の長さ保持と非無音、`apply_processing` のフェード→正規化→ゲイン順序、`extract_slice` の範囲／リバース、WAV 内蔵デコード、シグネチャ判定、不正な `KSS_FFMPEG` の非フォールバック、ffmpeg がある場合の圧縮デコード（無ければ理由を表示してスキップ）。
- **モデル・状態・レンダリング（`crates/kss-mad/tests/mad_state.rs` / `render.rs`）:** 既定状態、スライス追加/更新/削除と参照解除の原子的復元、スライス分割、失敗時不変、Redo 破棄、履歴上限、JSON 往復・検証、スライスのバイト一致・パイプライン順序・チャンネル変換、パターンのサンプル位置・velocity・ループ回数・末尾切り捨て・空パターン無音、PCM16 WAV の原子的書出と決定性。
- **DAW 統合（`crates/kss-container-daw/tests/mad_integration.rs`）:** 非破壊 `MediaStore` 登録とメタデータ、取込エラー時の状態不変、波形ピーク、自動スライスと 1 履歴 Undo、全無音エラー、編集・参照削除復元・分割、レンダ／書出、`daw_settings.mad` JSON の往復と不正入力時の原子性。
- **シェル統合（`crates/kss-app/tests/mad_shell.rs`）:** `ShellState` の MAD API、Score プロファイルで MAD 状態が無いこと、スライス/パッド/パターン/BPM/分割・Undo/Redo、コマンド経由の `mad.pattern_toggle` / `mad.undo` / `mad.redo`、WAV 書出のバイト一致と既存ファイル保護、未接続／接続後の試聴と編集リフレッシュで試聴音源が維持されること、プロジェクト v2 往復・欠落/`null`・不正拒否・v1 保持、未保存指紋。
- **UI 補助ロジック（`crates/kss-app/src/mad_ui.rs` の単体テスト）:** 数値入力パーサと範囲、波形ヒットテスト、分割位置、パラメータ要約、reduced-motion 時間、結果振り分け。
- **スモーク（`--smoke --profile daw`）:** `run_mad_smoke` が WAV 取込→ピーク→編集→Undo/Redo→レンダ／WAV 書出→Null 出力でのスライス／パターン試聴→プロジェクト往復を確認する。
- **手動確認（[手動検証チェックリスト](manual-checklist.md)）:** DAW/Score のタブ表示、8 パッド・16 ステップの実操作、音声のみで動画 UI が無いこと、実オーディオでの聴感・停止時クリック、ffmpeg 不在時の MP3/FLAC/OGG/M4A 明示エラー（`error_card`・状態不変）、任意 ffmpeg がある場合の各形式取込、大容量音声での待ち時間、Windows 実機。

## 12. 制限・残課題

- 固定 OLA・線形補間は高品質なタイムストレッチ／リサンプリングではない（周期音のうなり、高域の折り返し）。WSOLA・位相ボコーダ・帯域制限補間は将来課題。
- 動画・映像・字幕は対象外。音声だけの MVP。
- 圧縮形式のデコードは利用者提供の ffmpeg に依存し、再配布・同梱・自動取得は行わない。バージョン差で PCM が変わり得る。`KSS_FFMPEG` が不正な場合は `PATH` へフォールバックせず明示エラーになる。
- パターンは 1 本・16 ステップ・モノフォニック指定の MVP。複数パターン、チェイン、スイング、パラメータ自動化、MIDI 鍵盤へのパッド割当は未対応。
- スライスのフェードは線形のみ。波形上のドラッグ編集（フェードハンドル）、クロスフェードは未対応。波形クリックは選択と分割位置指定のみ。
- UI のデコード・自動スライス・DSP・合成・書出・ffmpeg 実行は現状 UI イベント内の同期処理で、背景ジョブ・進行中表示・キャンセル・世代ガードを持たない。OS ダイアログ待機のみ非同期。
- UI には適用前の自動スライス範囲プレビュー、パッド解除ボタン、名前編集入力、パッドからステップへの直接割当、パターン専用試聴ボタン（`mad_preview` は選択スライスを優先）が無い。対応する API は一部存在する。
- `selected_slice` はプロジェクトへ保存しない（`selected_step` のみ保存）。
- スライスをすべて削除しても `MediaStore` の原本は残り、孤児メディアの掃除 API は無い。
- 埋め込みメディアは既存同様プロジェクトを大きくする。大容量音声のページングやプロジェクト外参照ストレージは既存課題のまま。
