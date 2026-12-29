# プロジェクトファイル形式（kssproj JSON）

Kernel Sound Studio のプロジェクトは JSON 1 ファイル（推奨拡張子 `.kssproj`）です。
実ファイルの開く/保存は GPUI プラットフォームの OS ダイアログ
（Linux: xdg-desktop-portal 経由の Wayland ネイティブ選択、Windows: ネイティブダイアログ）
から行います。一時ディレクトリへの固定パス書き込みは行いません。

## 封筒

現行版は v2 です。v1 も互換読込できます（下記）。

```json
{
  "format": "kss-project",
  "version": 2,
  "application": "Kernel Sound Studio",
  "saved_profile": "daw",
  "document": { "...": "kss-core 音声ドキュメント JSON" },
  "daw_document": { "...": "統合 DAW（タイムライン・MIDI ノート・ミュージッククリップ）ドキュメント JSON" },
  "retro_document": null,
  "score": null,
  "daw_settings": {
    "sfz_path": "inst.sfz",
    "bit_reduction": { "bit_depth": 8, "target_sample_rate": 24000 },
    "pattern": {
      "bpm": 120.0,
      "selected_step": 0,
      "steps": [
        { "on": true, "note": 60, "velocity": 100 }
      ]
    },
    "mad": {
      "version": 1,
      "...": "音MAD 状態（下記「音MAD 状態」節）"
    },
    "plugins": [
      {
        "id": "mock.clap.gain",
        "name": "Mock CLAP Gain",
        "format": "clap",
        "latency_samples": 0,
        "state_base64": "..."
      }
    ]
  },
  "retro_settings": null
}
```

- **T37 統合形式:** DAW と Retro は単一の `DawState` として動作し、保存時は
  `daw_document` と `daw_settings`（`sfz_path` / `bit_reduction` / `plugins` /
  `pattern` / `mad`）だけを使用します。新規保存では `retro_document` と
  `retro_settings` は `null` です。`saved_profile` は `daw` または `score`
  （旧 `retro` は `daw` に正規化）です。
- スロットは現在のプロファイルで初期化されているコンテナ分だけが入り、他は `null` です。
- 音声/DAW ドキュメントと譜面の両方を含むプロジェクトは同時に開けません
  （エラー表示され、現在の編集は保持されます）。DAW と Score の切り替えは検証後に自動で行われます。
- **旧 v2 互換:** `retro_document` / `retro_settings` だけを持つ旧プロジェクトは、
  統合 DAW 状態へ自動移行して読み込みます。旧 v2 で DAW と Retro の両ドキュメントがある場合は
  `daw_document` に統合し、Retro ドキュメントの MIDI ノートを
  `daw_document` に無い分だけ取り込みます（`retro_settings` のパターンも未設定なら引き継ぎ）。
  統合が起きた場合は警告を返します。両設定スロットの値が競合する場合は `daw_settings` を優先し、
  警告を返します。

## DAW / Retro 設定（v2）

`daw_settings` に統合 DAW（Retro 機能を含む）の設定を保存します。
旧形式の `retro_settings` も互換読込します。コンテナが初期化されていないプロファイルでは
`null` です。

- `sfz_path`: SFZ 音源ファイルのパス。保存時はプロジェクト基準の相対パスへ寄せ、
  読込時はプロジェクトファイルのあるディレクトリ基準で解決します
  （絶対パスもそのまま読めます）。ファイルが存在しない場合でも読込は成功し、
  パスだけを保持して警告を表示します（再生時に明示エラーになり、再リンク後に再利用できます）。
- `bit_reduction`: ビット低減 FX の設定（`bit_depth` 1..=32 と `target_sample_rate`）。
  `null` は OFF です。範囲は対応ドキュメントのサンプルレートで検証されます。
- `plugins`: プラグインチェーンの状態列です。各要素はディスクリプタ
  （`id` / `name` / `format`（`clap` / `vst3`）/ `latency_samples`）と、
  プラグインが保存した状態バイト列の Base64（`state_base64`）を持ちます。
  読込時はチェーン順にロードして状態を復元します。T36 で VST3 ワーカー
  （`native/vst3-worker/kss-vst3-worker`、`KSS_VST3_WORKER` / `KSS_VST3_PLUGIN`）と
  `PluginFormat::Vst3` が実装済みのため、`format: "vst3"` のレコードも形式を保ったまま
  保存・復元の対象です（T38 でプラグインラック UI からの読み込み・パラメータ操作・状態保存/復旧・`daw.insert_vst3_plugin` コマンドと実 `sfizz.vst3` の往復検証まで統合済み）。
  環境に VST3 ワーカーが無い場合のロードは明示エラーになり、現在の編集は保持されます。
  VST3 の `id` は正規化済みのバンドル/モジュールパス文字列、`state_base64` はワーカーの
  状態形式（`"KSSVST3\0"` ヘッダ等）を Base64 化したものです。パス不在・ワーカー不在・
  破損 Base64 はロード検証またはプラグイン復元で明示エラーになり、ドキュメント／編集は
  差し替え前に検証されるため保持されます（`project_file` の T38 テスト）。
- `pattern`: 16 ステップパターンです。`bpm`、任意の `selected_step`（0..16、互換のため
  欠落可）、`steps`（16 件の `{on, note, velocity}`）。旧 `retro_settings.pattern` も
  同じスキーマで読み込みます。`daw_settings` と `retro_settings` の両方がある場合は
  DAW 側を優先し、空パターンかつ Retro 側が非空なら Retro 側を採用します。
- `mad`: 音MAD 状態（Audio-only、スキーマ `version: 1`）です。新規保存では
  `daw_settings` に必ず書き出し、`mad` が無い／`null` の v2 設定オブジェクトは空の既定状態として
  読み込みます。詳細は次節「音MAD 状態（`daw_settings.mad`）」を参照してください。

プラグイン状態は「最後に保存された状態」（ロード時・状態保存時・パラメータ設定時に同期）を
書き出します。処理中に変化する内部状態はプラグインの状態形式に含まれる範囲でのみ保持されます。

### 音MAD 状態（`daw_settings.mad`、v1）

`daw_settings.mad` は DAW プロファイルの音MAD 音声ワークフロー（Audio-only）の状態です。既存の Retro パターン（`daw_settings.pattern`）とは独立したフィールドで、`version: 1` を持ちます。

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
          { "on": true, "slice": "s1", "pitch": 0, "velocity": 100 },
          "...": "残り 15 件も同形（合計 16 要素）"
        ]
      }
    }
  }
}
```

| フィールド | 型 | 範囲・規則 |
| :--- | :--- | :--- |
| `version` | 整数 | 必須。`1` のみ受理し、未知版はエラー。 |
| `slices` | 配列 | 0 件以上。`id` は重複禁止、`[A-Za-z0-9_-]{1,64}`。順序は一覧表示順。 |
| `slices[].name` | 文字列 | 空でなく最大 200 文字（Unicode スカラー数）。 |
| `slices[].media_id` | 文字列 | 64 桁の小文字 16 進 SHA-256。既存 `daw_document.media`（`MediaStore`）に存在すること。 |
| `slices[].start` / `end` | 非負整数 | 元メディアのネイティブ SR フレーム位置。`0 <= start < end`。`MediaRecord.frame_count()` が既知なら `end <= frame_count`。 |
| `slices[].pitch` | 整数 | 半音 `-24..=24`。 |
| `slices[].stretch` | 数値 | 有限値 `0.25..=4.0`（`1.0` で無伸縮）。 |
| `slices[].reverse` | 真偽値 | ピッチ／ストレッチ後の波形を反転。 |
| `slices[].gain_db` | 数値 | 有限値 `-60.0..=24.0`。 |
| `slices[].fade_in` / `fade_out` | 非負整数 | 出力（プロジェクト SR）フレーム。適用時に長さへクランプ。 |
| `slices[].normalize` | 真偽値 | フェード後のピークを 1.0 に正規化（無音は無変更）。 |
| `pads` | 配列 | 必ず 8 要素。各要素は `null` または既存スライス `id`。 |
| `pattern.bpm` | 数値 | 有限値 `20.0..=400.0`。 |
| `pattern.selected_step` | 整数 | 任意（欠落時は `0`）。`0..=15`。保存時は常に書き出す。 |
| `pattern.steps` | 配列 | 必ず 16 要素。各要素は `{on, slice, pitch, velocity}`。 |
| `steps[].on` | 真偽値 | 発音 ON/OFF。 |
| `steps[].slice` | `null` または文字列 | 既存スライス `id`。`on == true` なら非 `null` 必須。 |
| `steps[].pitch` | 整数 | ステップ加算ピッチ（半音）`-24..=24`。実効値は `slice.pitch + step.pitch` を ±24 にクランプ。 |
| `steps[].velocity` | 整数 | `1..=127`。振幅 `velocity / 127`。 |

互換読込・検証・保存:

- **欠落・`null`:** v2 の `daw_settings` オブジェクトで `mad` が無い、または `null` の場合は空の MAD 状態（スライス 0、`pads` 8 個すべて `null`、BPM 120.0、16 ステップすべて `on: false`・`slice: null`・`pitch: 0`・`velocity: 100`）として読み込みます。警告は出しません。`daw_settings` スロット自体が `null` または存在しない場合（v1 など）は、現在の MAD 状態を保持します。
- **旧スロット互換:** `retro_settings.mad` も同じスキーマで互換読込します。`daw_settings.mad` と `retro_settings.mad` の両方がある場合は `daw_settings` を優先し、内容が異なる場合は警告を返します（片方だけなら採用）。
- **検証:** 型・範囲・ID 重複・`media_id` の存在・`end <= frame_count`・パッド／ステップ参照の整合を、ドキュメント差し替え前にすべて検証します。1 件でも不正な場合（未知 `version`、不正な `velocity: 0`、存在しないスライス参照、`on: true` かつ `slice: null` など）はプロジェクト読込全体を失敗させ、現在の編集と現在の MAD 状態を保持します。
- **保存・履歴:** `slices`・`pads`・`pattern`（`selected_step` を含む）を書き出します。表示用の選択スライス（`selected_slice`）は保存しません。読み込みで構築した MAD 状態の Undo/Redo 履歴は空になり、`daw_settings.mad` の変更も v2 JSON 指紋による未保存判定に含まれます。
- **メディア:** スライスは既存 `MediaStore` の `MediaId` を参照し、専用コピーを持ちません。原本バイト列は既存の埋め込み／外部参照・SHA-256 検証・相対パス規則で永続化されます。スライスを削除しても原本は残ります。スライス削除時は参照するパッドを `null`、ステップの `slice` を `null` にし、ON なら OFF にして、1 回の Undo で復元します。
- **音声形式:** プロジェクト読込時に圧縮メディアを再デコードしません。スライス描画・波形表示時に WAV は内蔵デコーダ、MP3／FLAC／OGG／M4A は任意の ffmpeg（`KSS_FFMPEG` → `PATH`、非同梱）を使い、不在時はその操作だけ明示エラーにします。詳細は [音MAD 音声 MVP 仕様](mad-audio-spec.md) を参照してください。

### v1 互換

- `version: 1` のプロジェクト（設定スロット無し）も読み込めます。
  その場合は SFZ パス・ビット低減・プラグインチェーン・パターン・MAD 状態は現在の設定を保持します
  （T37 統合後の新規状態は、DAW も Retro も共通の既定として **8 bit / 24 kHz のビット低減 ON**・
  プラグイン無し・空パターン）。旧 v2 で欠落した `pattern` も現在のパターンを保持します。
- v2 のファイルで設定スロットが `null` の場合も同様に現在の設定を保持します。
  設定スロットがオブジェクトの場合は SFZ パス・ビット低減・プラグインチェーンを
  丸ごと置き換えます（`sfz_path` / `bit_reduction` の `null` は解除を意味します）。
  同じオブジェクトで `mad` が欠落／`null` の場合は空の MAD 既定状態へ置き換えます（上記「音MAD 状態」節）。
- 対応版は 1 / 2 です。それ以外（例: 999）はエラーになり、現在の編集は保持されます。

## ドキュメント JSON（`kss-document` v1、`kss-score` v1）

- テンポマップ（サンプルレート＋テンポイベント）、トラック、クリップ、リージョン
  （トリム/フェード）、ノート、マーカー、オートメーション、および譜面の
  パート/小節/音符/指示/スタッフ属性を、安定 ID とエンティティ版と一緒に保持します。
- DAW（および音声）ドキュメントは、トラックの音量（`gain_db`）・パン（`pan`）と
  マスターバス音量（`master.gain_db`）も保持します。旧形式でこれらが無い場合は
  `0 dB` / 中央として読みます（後方互換）。範囲外の値は検証で拒否されます。
- DAW タイムライン／ミキサー（T17）の永続化は上記トラック（名前・ミュート・ソロ・音量・パン）、クリップ／リージョン（配置・トリムオフセット・長さ・フェード）、メディア参照、`master.gain_db` で完結します。選択状態・再生位置・ドラッグ中の状態は永続化しません（再生位置は共有トランスポート側）。
- ドキュメント/譜面のリビジョンも保持します。読込後に新規編集すれば Undo/Redo が効きます
  （読込自体は履歴に積まれません）。

## メディア参照（非破壊）

- クリップは内容ハッシュ（SHA-256 の 16 進 `MediaId`）でメディアを参照します。
- メディアエントリには `original_name`、`source_path`（取り込み元。
  保存時はプロジェクト基準の相対パスへ寄せます）、`byte_len` と
  `data_base64`（原本バイト列の Base64 埋め込み）を保持します。
  プロジェクト単体で完結して開けます。
- `data_base64` を欠く外部参照のみのエントリも読めます。その場合は
  `source_path`（相対ならプロジェクトファイルのあるディレクトリ基準）を
  読んで埋め込みます。参照先が無い/読めない場合はエラーになり、
  現在の編集は変更されません。

## 読込時検証（1 件でも失敗すれば現在の編集は保持される）

- 形式名・版の一致、必須フィールドと型
- メディアの SHA-256 と `byte_len` の一致、埋め込みの有無
- ID の重複、クリップ→メディア、リージョン→トラック/クリップ、
  ノート→MIDI クリップ、レーン→トラック、小節→パート等の参照整合性
- パラメータ範囲（リージョン、ノート、フェード、テンポ、調号など）と、
  判明しているフレーム数に対するリージョン範囲
- v2 設定の型と範囲（ビット深度、サンプルレート、プラグイン形式、状態 Base64 の復号可否、音MAD のスキーマ／値域／参照整合）、
  設定スロットと対応ドキュメントの組の整合性

## 保存・書出

- WAV 書出、MusicXML 保存、プロジェクト保存はいずれも「同一ディレクトリの一時ファイルへ
  書いて rename」する原子的書き込みです。失敗しても既存ファイルは壊れません。
  音MAD の WAV 書出（ループ 1..=64、プロジェクト SR・ステレオ・PCM16、末尾超過は切り捨て）も
  同じ原子的書込を使い、WAV 入力のみなら同一状態からバイト一致する WAV を書き出します。
- プロジェクト保存に成功すると、そのファイルが現在の保存先として記録され、
  未保存状態は解消されます（同時に自動保存コピーは削除されます）。
- WAV 読込はデコード結果（サンプルレート/チャンネル/フレーム数）つきでメディアへ取り込み、
  トリム/フェードはリージョン（非破壊パラメータ）として保持されます。
  書き出し時はリージョン適用後の PCM16 WAV が出力されます。

## 自動保存と起動時復旧

- 編集を検知してから既定 30 秒（`autosave_interval`）経過すると、現在の内容を
  自動保存ファイルへ原子的書き込みします（自動保存だけでは「保存済み」にはなりません）。
- 自動保存パスは環境変数 `KSS_AUTOSAVE_PATH`、次に
  `$XDG_STATE_HOME/kernel-sound-studio/autosave.kssproj`、
  `$HOME/.local/state/kernel-sound-studio/autosave.kssproj` の順で決まります。
- 起動時に自動保存ファイルがあれば復旧します。復旧直後は未保存として扱われ、
  もとのプロジェクト保存先（自動保存時に併記）も引き継ぎます。
  明示的にプロジェクト保存すると未保存が解消し、自動保存コピーは削除されます。
- 自動保存ファイルには通常の v2 プロジェクトと同じ封筒に `project_path` を
  追加した形式で保存します（メディア/SFZ パスは自動保存ファイル基準の相対パス）。

## 未保存の終了確認

- 未保存の変更がある状態でウィンドウを閉じようとすると、終了は止められて
  「保存して終了 / 保存せず終了 / キャンセル」の確認が表示されます。
  ヘッダーの「終了」ボタンも同じ確認を経ます。
- 「保存して終了」は現在の保存先へ保存してから終了します（保存先が無ければ
  保存ダイアログを開きます）。「保存せず終了」は自動保存コピーも削除して終了します。
- 未保存判定は内容指紋（v2 JSON 全体の SHA-256）でドキュメント・設定・プラグイン状態を
  まとめて比較するため、コマンド経由でない直接編集も検知します。

## 既知の制限・フォローアップ

- プラグイン状態は最後に保存されたスナップショットを書き出します
  （パラメータ設定時に同期されますが、処理中の内部状態はプラグインの
  状態形式に含まれる範囲のみです）。
- 埋め込みメディアによりプロジェクトファイルは元の WAV より大きくなります
  （Base64 で約 4/3）。外部参照のみの運用は上記の通り可能です。

## 7. ユーザープリセット（VST3 / CLAP、プロジェクト v2 とは独立）

プラグインの現在状態を名前付きで保存するユーザープリセットは、プロジェクトファイルとは別に
次の優先順位で解決したディレクトリの `presets.json` に保存します（`crates/kss-app/src/preset.rs`）。

1. 環境変数 `KSS_PRESET_DIR`
2. `$XDG_DATA_HOME/kernel-sound-studio/presets`
3. `$HOME/.local/share/kernel-sound-studio/presets`
4. 一時ディレクトリ配下のフォールバック

形式は JSON 配列で、各要素は次の通りです。

```json
{
  "name": "Warm Pad",
  "plugin_id": "sfizz.vst3 の正規化パス（VST3）/ CLAP のホスト ID",
  "plugin_name": "sfizz",
  "format": "vst3",
  "state_base64": "プラグイン状態バイト列の Base64",
  "created_at": "2026-12-27 12:34:56 UTC"
}
```

同一 `plugin_id`＋`name` への保存は更新、削除は該当要素のみ除去します。読み書きは一時ファイル＋
rename で行い、既存 `presets.json` が破損している場合は上書きせず明示エラーを返します。読込時は
対象プラグインのディスクリプタ ID と一致するプリセットのみ適用し、Base64 破損・対象外プラグイン・
状態適用失敗は既存のプラグイン状態／編集を保持してエラーを表示します。UI は対象プラグインの
プリセット一覧（最大 20 件表示・残りは件数表示）から「読込」「削除」を実行できます。
