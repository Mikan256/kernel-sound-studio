# 初期記譜範囲（score-subset）

[README](../README.md) / [アーキテクチャ](architecture.md) / [ロードマップ](roadmap.md) / [ADR-0004](decisions/0004-score-engraving-from-scratch.md)

本書は、譜面機能の **初期記譜範囲** を明記します。範囲外の機能は「後続」または「対象外」として扱い、初期版の受け入れ条件には含めません。

## 1. 方針

- 譜面は外部エングレーバに頼らず **一から作成** します（[ADR-0004](decisions/0004-score-engraving-from-scratch.md)）。
- レイアウトは **純 Rust ヘッドレス** で実装し、GPUI から分離します。GPUI 層は描画のみを担います。
- 音楽フォントは **Bravura（OFL）** を使用します。
- MusicXML は **MusicXML 記譜整形** の対象として取り込み、自前モデルへ正規化します。
- 外部エングレーバは **テスト用のみ** とし、製品動作には組み込みません。
- 互換性の合格基準は **MuseScore 往復** とします（§5）。

## 2. 初期版で扱う範囲（In）

### 2.1 楽譜構造

| 項目 | 初期範囲 |
| :--- | :--- |
| パート数 | 複数パート（3 パート以上を含む）。パート追加・削除、パート名・略称、パートごとのスタッフ数に対応 |
| スタッフ数 | パートごとに 1 以上（例: ト音記号＋ヘ音記号のピアノ編成を基本形とする複数スタッフ） |
| パート段組み | 複数パートを同一システムへ縦配置し、パート間スペーシング、`<part-group>` 単位の範囲括弧（bracket/brace/square/line/none）とグループ間スペーシング、全パートのシステム括弧、複数スタッフパートの中括弧、パート名／略称とグループ名を表示 |
| 音部記号 | ト音記号（G）、ヘ音記号（F）。パート先頭でのみ変更可 |
| 拍子記号 | 4/4、3/4、2/4、6/8、2/2、3/2、2/4 系の単純・複合の基本形（分子・分母は数値で表現できるもの） |
| 調号 | 長短調の基本調号（♯/♭ 7 個まで）。キーシグネチャとして保持 |
| 小節 | 1 小節の音価合計を拍子に合わせる。途中で拍子変更可 |
| 小節線 | `BarlineKind`（regular/light-light/light-heavy/heavy-light/heavy-heavy/tick/short/dashed/dotted/hidden/none）ごとに線幅・太さを描き分け、リピート時は繰り返しドット（`GlyphRole::RepeatDot`）も置く |
| パートグループ | MusicXML `<part-group>` は開始・終了・記号・小節線・名前・略称をモデルに保持し、グループ範囲・括弧・名前・グループ間スペーシングを往復させる（§8.4） |

### 2.2 音符・休符

| 項目 | 初期範囲 |
| :--- | :--- |
| 音符 | 全音符、2 分音符、4 分音符、8 分音符、16 分音符、付点音符（1 付点まで） |
| 休符 | 同等の音価の休符、付点休符（1 付点まで）。`<rest measure="yes"/>` は「全休符」として正規化し、小節中央に置き、書き出し時に全小節休符として戻す（§8.4） |
| 和音 | 同一時点の複数音（コード） |
| 声部 | スタッフあたり最大 2 声部。第 1 声部は上向き、第 2 声部は下向きを基本とし、同時刻の声部間は水平方向へずらして符頭・符幹の衝突を避ける（§8.4） |
| タイ | 同一音高間のタイ |
| ビーム | 8 分・16 分音符の自動ビーム（手動ビーム変更は後続）。複数声部では声部ごとにビームを分離する |
| 連符（タプレット） | 基本連符。少なくとも 3 連符（トリプレット）を含める。`bracket`/`show-number` を保持し、レイアウトでは括弧（`LineKind::TupletBracket`）と数字（`TextRole::TupletNumber`）を配置する。複雑な連符（5 連符以上、入れ子状の連符）およびポリリズムは後続 |
| 臨時記号 | ♯、♭、♮ およびダブルシャープ／ダブルフラット（MusicXML から保持） |
| 音高範囲 | ピアノ鍵盤相当（MIDI 21〜108）を想定した音高表現 |

### 2.3 記譜要素

| 項目 | 初期範囲 |
| :--- | :--- |
| 強弱記号 | `pp, p, mp, mf, f, ff, sfz` など基本系（配置は流用可能な範囲）。スタッフ直下へ置き、歌詞・テンポ・連符数字と重ならないよう縦方向にずらして配置する（§8.4） |
| ヘアピン | クレシェンド／デクレシェンド（`wedge` start/stop）の 2 本線図形。既存テキスト・強弱と重ならない縦位置を選ぶ（§8.4） |
| テンポ | テンポテキスト、`♩=120` 形式のメトロノーム記号（BPM 数値として保持） |
| スラー | 基本スラー（開始・終了） |
| スタッカート／アクセント | 基本的なアーティキュレーション（複雑なものは後続で拡張） |
| 歌詞 | 1 行分の歌詞（音符への割り当て）。スタッフ直下へ置き、強弱と重ならないよう配置する |
| 小節番号・リハーサル記号 | 表示のみ（編集は後続でよい） |

### 2.4 MusicXML

- 上記範囲の MusicXML を **インポート** し、自前モデルへ記譜整形して取り込む。
- 上記範囲のモデルを MusicXML へ **エクスポート** する。
- 複数パートの `score-part`／`part`（パート名・略称・楽器名・パート別スタッフ数・各パートの音符／小節／属性）および `<part-group>`（開始・終了・記号・小節線・名前・略称）を往復し、1 パート譜の往復も維持する。
- 範囲外の要素を含む MusicXML は、破棄せず「保持したまま編集対象外」または不備として警告する（無言で落とさない）。

## 3. 後続範囲（将来扱うが初期版の受け入れ条件外）

- パートグループの精密制御（入れ子グループの複合括弧合成、グループ記号・小節線・グループ名の細かい制御、パート順序変更）
- 装飾音（グレースノート）、複雑な連符（5 連符以上、入れ子状の連符）、ポリリズム、跨スタッフのビーム／タイ
- ハーモニー記号、フィギュアバス、コードダイアグラム
- 複雑なスラー制御、ペダル記法
- 変拍子を小節途中で切り替える高度な表記、ポリメーター、多調性表記
- 歌詞の複数行、メロディック・クレフ、複数楽器のパート順序変更などの高度編集
- ページ／システムの手動レイアウト調整（改行・ページ送りの手動制御）

## 4. 対象外（初期版では扱わない）

- 外部エングレーバを製品動作に組み込むこと（テスト用のみ、§5）
- 画像スキャン譜面の読み取り（OMR）そのもの
- 印刷に特化した組版機能（初版の主目的は MusicXML 往復と画面編集）

## 5. MuseScore 往復の基準

合格条件は次の往復が成立することです。

1. 基準 MusicXML（初期記譜範囲内）を本アプリへインポートする。
2. 本アプリのモデルから MusicXML へエクスポートする。
3. エクスポート結果を MuseScore へインポートし、音高・音価・小節・声部・スタッフ・テンポ・調号・拍子・連符（基本連符、少なくとも 3 連符）が (§2 の範囲で) 保たれることを確認する。
4. MuseScore 側の表記ゆれは、意味（音高・リズム・構造）が保たれていれば差分として許容する。レイアウトのピクセル一致は要求しない。

テスト用の基準データ生成に外部エングレーバ（MuseScore 等）を使ってよいが、製品の実行経路には含めません。

CI では Verovio オラクル（`verovio==6.5.0`）をダウンロードして `KSS_VEROVIO_DIR` に展開し（§8.4）、`crates/kss-score-xml/tests/verovio_oracle.rs` が往復を検証します。取得できない場合は明示スキップし、製品コードへの外部依存は入れません。

## 6. レイアウト分離

- 純 Rust ヘッドレスレイアウトは、モデル＋フォント計測情報からグリフ配置（位置・サイズ・順序）を決定します。
- この層は GPUI に依存しません。GPUI 層は結果を受け取って Bravura (OFL) グリフを描画するだけにします。
- したがってレイアウトは単体テストでき、GPUI を起動せずに往復テストを自動化できます。

## 7. Open Questions（未決事項）

- 「1 パート・最大 2 スタッフ」の初期制限は T15 で複数パート・パート別スタッフへ拡張済みです。`<part-group>` 単位の括弧・スペーシング・名前は §8.4 で扱い、グループ順序編集と入れ子合成は後続範囲として残ります。
- 基本連符（少なくとも 3 連符）の表記規則（括弧・数字の表示、ビームとの関係）は §8.4 で確定しました。


## 8. T8 実装状況（最小縦切り）

### 8.1 純 Rust ヘッドレスレイアウト（`crates/kss-score-layout`）

- GPUI 非依存（依存は `kss-core` / `kss-score-model` のみ）。SMuFL 準拠の
  Bravura (OFL 1.1) グリフコード・計測表（`smuel`、53 グリフ、1 em = 4 staff spaces）を
  静的表として内蔵し、外部エングレーバやフォントパーサを製品動作に組み込まない。
- 記譜整形（`engrave`）: クレフ別音高位置、調号／臨時記号の判定、付点、符幹方向
  （和音平均・明示指定対応）、8分以上の自動ビーム（明示 begin/continue/end は尊重）。
- 記譜整形の完成度（T20）:
  - 連符: 括弧（`LineKind::TupletBracket`、3 本線でフック付き）と数字（`TextRole::TupletNumber`）。
    `bracket=no` は括弧なし、`show-number=none/both/actual` に応じて数字を表示する。
  - ヘアピン: クレシェンド（start=`crescendo`）／デクレシェンド（`diminuendo`）を 2 本線
    （`LineKind::Hairpin`）で描き、開始→終了の水平線を引く。既存テキスト・強弱と重ならない縦位置を選ぶ。
  - リピート／小節線種別: `BarlineKind` ごとに細線・太線・破線・点線・短線・なしを描き分け、
    リピート時はドット（`GlyphRole::RepeatDot`、2 点）を小節内側に置く。
  - 全小節休符の正規化: `<rest measure="yes"/>` を `note_type=Whole` の休符として取り込み、
    レイアウトでは小節中央に全休符グリフ（U+E4E3）を置き、書き出しでは `<rest measure="yes"/>` へ戻す。
  - 複数声部・歌詞・強弱・テンポ・連符数字の衝突回避: 声部は第 1 声部上向き・第 2 声部下向きが
    基本で、同一時刻の声部間は水平にずらす。歌詞・強弱・テンポ・言葉・連符数字（`TextRole` に
    `staff` を持たせて同一スタッフ判定）を後段の衝突検出で縦方向へずらし、重ならないようにする。
  - パートグループ: `<part-group>` をモデルに保持し、範囲括弧（bracket の爪付き・brace・square/line・none の
    無表示）とグループ名・グループ間スペーシング（`LayoutOptions::part_group_gap_spaces`）を描く。
    パート名が長い場合はラベル余白を自動で広げ、パート間スペーシングはグループ境界で増える。
- レイアウト（`layout`）: 符頭（全／2分／黒）、符幹、旗、ビーム、付点、臨時記号、
  加線、休符、タイ、スラー、基本強弱（SMuFL グリフ／未対応はテキスト）、
  テンポ・言葉・リハーサル・歌詞・小節番号のテキスト、クレフ・調号・拍子の段頭配置、
  音価に基づく水平スペーシング、幅／高さによる自動改段・改ページ。
- マルチパート段組み（T15）: パート順にスタッフを縦配置し、パートごとのスタッフ数、
  パート間スペーシング（`part_gap_spaces`）、全パートのシステム括弧（`LineKind::Bracket`）、
  複数スタッフパートの中括弧（`LineKind::Brace`）、パート名／略称のテキスト
  （`TextRole::PartName` / `PartAbbreviation`、先頭段はパート名・後続段は略称）を配置する。
  パート別の小節配置は `MeasureLayout::part_id` と `SystemLayout::parts` で保持する。
- パートグループ段組み（T20）: `<part-group>` がある場合はその範囲ごとに括弧（`bracket` は爪付き、
  `brace` は中括弧スタイル、`square`/`line` は縦線のみ、`none` は無表示）を描き、グループ名
  （`TextRole::PartGroupName`）とグループ間スペーシング（`part_group_gap_spaces`）を入れる。
  グループ範囲外のパートは通常のパート間隔で並ぶ。
- 再生カーソル: ティックおよびテンポマップ経由のサンプル位置から、ページ・段・
  小節・座標を返す（`LayoutResult::cursor_at_tick` / `cursor_at_sample`）。
- 決定論的ゴールデンスナップショット: `crates/kss-score-layout/tests/fixtures/subset_layout.golden` /
  `multipart_layout.golden` と `crates/kss-score-layout/tests/layout_golden.rs`
  （1 パートの既存スナップショット、3 パートの段組み・括弧・スペーシング、同一入力 2 回の一致、
  要素網羅、加線／スラー、改ページ、カーソル移動、連符・リピート・ヘアピン・全休符・複数声部・衝突回避、
  パートグループの括弧・スペーシング・名前を含む）。外部エングレーバはテスト用オラクルとしてのみ扱い、
  必須テスト・製品経路には入れない。

### 8.2 譜面コンテナとプロファイル統合（`crates/kss-container-score` / `crates/kss-app`）

- ヘッドレス状態（`state`）: 一から譜面作成（既定ピアノ 1 パート・2 スタッフ・4/4・ハ長調・
  4 小節）、音価／休符／音高指定の音符入力、選択（前後移動・ID 指定）、音高／臨時記号／
  音価／休符切替の編集、削除、歌詞編集、MusicXML 入出力、コマンドベース Undo/Redo、
  再生イベント取得と再生カーソル時計（サンプル位置）、歌詞 IME の
  composition → confirm → commit／cancel（commit は Undo 対象）。
- マルチパート編集（T15）: パート追加（名前・略称・パート別スタッフ数、既存小節構成へ同期）、
  パート削除（級聯削除・最後の 1 パートは削除不可）、パート名／略称変更、アクティブパート
  切替、パート別スタッフ指定での音符入力。小節の追加・挿入・削除は全パートへ一括適用され、
  `ScoreCommand::Batch` により 1 回の Undo/Redo 単位になる。再生イベントと MusicXML は
  全パートを保持する。
- GPUI ネイティブ Canvas（`canvas`）: `kss-score-layout` の配置結果を描くだけ。
  五線・小節線・符幹・ビーム・加線・タイ／スラー・符頭・休符・クレフ・調号・拍子・
  強弱・歌詞・テンポ・小節番号をページ座標から変換して描画し、選択ハイライトと
  再生カーソルを重ねる。歌詞入力は `gpui-component` の `InputState`（IME 対応の
  単一行テキスト入力）を `lyric_input` で生成し、composition／Enter 確定を状態へ接続。
- コンテナ契約（`ScoreEditorContainer`）: `SCORE_EDITOR_MANIFEST` の
  `bravura-font` / `score-layout` 資産は初期化時にのみロードされる。
  `kss-app` の Score プロファイルへ実体登録し、譜面ネイティブ Canvas パネル・編集
  ツールバー・歌詞 IME 入力欄・MusicXML ファイル入出力・再生スモークを提供する。
  DAW／Retro プロファイルでは譜面コンテナを初期化せず、譜面資産もロードされないことを
  テストで検証する。

### 8.3 検証

- `cargo test --workspace`: レイアウトゴールデンスナップショット（1 パート／3 パート）、
  `kss-container-score` の E2E（新規作成→音符入力／編集→Undo/Redo→歌詞 IME→再生カーソル→
  MusicXML 書出→再取込、および 3 パート作成→パート編集→入力→再生→MusicXML 往復）、
  `kss-score-model` / `kss-score-xml` の 3 パートモデル・MusicXML 往復・再生イベント、
  `kss-app` のプロファイル分離・シェル経由 E2E、既存 1 パートテストを実行。
- `cargo clippy --workspace --all-targets -- -D warnings` と
  `cargo fmt --all -- --check`。
- `cargo run -q -p kss-app -- --smoke --profile score`:
  `initialized=[score-editor] assets=[bravura-font,score-layout]` の上で
  新規→入力→編集→Undo→再生カーソル→MusicXML 書出／再取込を一巡。
- DAW 向け `--smoke --profile daw` は既存の音声編集・DAW コンテナ手順を維持し、
  譜面資産が未ロードであることを確認する。

## 9. 残課題（T8 最小縦切り・T14・T15 の範囲外）

- **Bravura フォント本体の同梱／登録（実装済み）**: `assets/fonts/Bravura.otf`
  （Bravura 1.392）と SIL OFL 1.1 本文（`assets/fonts/OFL.txt`）を同梱し、
  `kss-container-score` の `font` モジュールが `include_bytes!` で埋め込む。
  起動時（Score プロファイルのみ）に GPUI テキストシステムへ登録し、Canvas は
  実 Bravura (SMuFL) グリフをシェーピング描画する。フォント未登録・登録失敗時は
  panic せず符頭の矩形フォールバックに切り替える。出典・ハッシュ・登録タイミングは
  §10 に記録する。
- **高度な記譜整形**: 全小節休符の自動正規化、連符の括弧・数字の本格配置
  （モデルの連符と再生は対応済み）、ヘアピンの図形描画（現状は `wedge:...`
  テキストのプレースホルダ）、メトロノーム記号の SMuFL グリフ化（現状はテキスト）、
  複数声部間の符幹・休符衝突回避、音符・歌詞・強弱・テンポ間の衝突回避、
  調号の標準オクターブ配置の精密化、パート先頭以外のクレフ／調号／拍子変更の
  属性配置の完全化、マルチ小節・段／ページ跨ぎのタイ／スラー分割描画、
  リピート記号・小節線種別の描画、その他の記譜詳細。
- **手動レイアウトとテキスト**: 手動ビーム変更、ページ／システムの手動改行、
  印刷向け改ページ制御、歌詞の音節分割・複数行、歌詞以外のテキスト編集 UI。
- **UI 操作の拡張（T14 で実装済み）**: Canvas 上のマウスヒットテストによる
  音符クリック選択・選択ハイライト更新、横ドラッグ／←→移動による音符の横移動
  （小節内オフセット変更、16 分グリッドへスナップ）、選択削除、単一音符の
  コピー／ペースト（貼付けは入力カーソル位置へ新規 ID で挿入し、タイ／ビーム／
  スラー／連符の記号は引き継がない）、ホイール横・縦スクロール、ズーム、
  ページ送り（複数ページ対応）、再生カーソルの表示追従を実装した。
  座標写像とヒットテストは `kss-container-score` の `viewport` モジュール
  （GPUI 非依存）に切り出し、描画とマウス入力で共有する。新規譜面の小節数指定
  （4／8／16 小節ボタン）と小節の追加・挿入・削除（後続小節の繰り上げ／繰り下げ、
  最後の 1 小節は削除不可）も実装し、ツールバー／ショートカット
  （Ctrl+C／Ctrl+V、Delete、PageUp／PageDown、Alt+←／→、コマンドバスの
  `score.*`）から操作できる。複数選択・縦ドラッグによる音高変更は T21（§11）で実装した。
  残課題: Wayland 実機でのマウス操作・ホイール・実機 OS IME での日本語変換確定の
  手動確認（`InputState` 経路と headless の composition 更新は実装・テスト済み）。
- **MusicXML と外部オラクル**: MusicXML 範囲外要素の「保持編集」UI は未実装（T21 では取込時の
  未対応要素・警告を表示するだけ。§11）。
  MuseScore バイナリがこの環境に無いため、MuseScore を実際に起動した往復確認は
  スキップされた（任意実行テストのみ用意）。MusicXML の自前往復は意味保持をテスト済み。
- **複雑な連符・ポリリズム・跨スタッフのビーム／タイ・手動ビーム／改行**は §3 の後続範囲。
- **マルチパートの残課題（T15）のうち T20 で完了した範囲**: `<part-group>` の保持（記号・小節線・名前・
  略称・範囲）、グループ単位括弧・グループ名・パート間スペーシング（グループ境界で増える）、
  パート名ラベル余白の自動拡張は §8.4 で実装し、パート順序変更とパート名／略称入力 UI は
  T21（§11）で実装した。残課題は入れ子グループの合成描画、
  空スタッフの非表示、パートごとに異なる拍子／調号の完全な同時表示、複数パートの同時選択、
  パート別 MIDI チャネル／音色割当。再生は全パートを単一イベント列へまとめる。
  MuseScore 実機での 3 パート往復確認は `KSS_MUSESCORE_CMD` 設定時のみ実行する（任意実行テスト）。

## 8.4 T20 実装状況（記譜整形の完成度向上＋CIオラクル）

### 8.4.1 記譜整形（`crates/kss-score-layout`）

- 連符の括弧・数字: `TupletBracket`（開始→終了の水平線＋両端フック）と `TupletNumber`（数字）。
  `bracket` が `Some(false)` の連符は括弧を描かない。`show-number` は `actual`（既定、actual-notes の数字）、
  `both`（`actual:normal`）、`none`（数字なし）を扱う。`time-modification` の actual/normal から数字を補う。
- ヘアピン: `DirectionKind::Wedge` の start→stop を 2 本線で描く。crescendo は左小・右大、
  diminuendo は左大・右小。テキスト・強弱グリフと重ならない縦位置へずらす。
- 反復記号・小節線種別: `BarlineKind` の全種別を描き分け（細線／太線／破線／点線／短線／なし）、
  リピート時は小節内側に 2 点（`GlyphRole::RepeatDot`）を置く。`regular`＋リピートは
  heavy-light／light-heavy として描く。
- 全休符の正規化: `<rest measure="yes"/>` は `note_type=Whole` として取り込み、レイアウトでは
  スタッフ内で唯一の全休符であれば小節中央に全休符グリフを置く。書き出しでは小節休符として戻す。
- 複数声部・歌詞・強弱の衝突回避: 声部 1 は上向き、声部 2 は下向きを基本とし、同時刻の声部間は
  水平方向へずらす。歌詞はスタッフ直下、強弱はスタッフ直下へ置く。`PlacedText::staff` と
  同一スタッフ・同一側（上/下）の矩形で後段に衝突検出し、重なるものは縦へずらす。
- パートグループ: `<part-group>` 単位の括弧（`bracket`爪付き・`brace`・`square`/`line`縦線・`none`無表示）、
  グループ名（`TextRole::PartGroupName`）、グループ間スペーシング（`part_group_gap_spaces`）を配置する。

### 8.4.2 MusicXML／プロジェクト往復（`crates/kss-score-xml`／`crates/kss-score-model`）

- モデル: `PartGroup { number, group_symbol, group_barline, group_name, group_abbreviation, start_part, end_part }`。
  `Score::part_groups()` で保持し、プロジェクト JSON の `part_groups` 配列へ保存する（旧 JSON は空として読める）。
- 取込: `part-list` の `<part-group type="start" number="N">` … `<part-group type="stop" number="N"/>` を
  観測し、開始後の `score-part` を範囲に含める。未閉鎖／二重開始／開始なし停止は警告してスキップする。
- 書出: パートの XML ID 順序から start/end を解決し、`<part-group>` を外側から開いて内側から閉じる形で
  `part-list` へ書き出す（入れ子合成にも対応）。未知／範囲外グループは捨てるせず、範囲が解決できるもののみ出す。
- 全休符: 取込で `Whole`、書出で `<rest measure="yes"/>`（小節内で唯一の全休符のみ）として往復させる。

### 8.4.3 CI オラクル（Verovio／MuseScore）

- テスト用オラクルは `crates/kss-score-xml/tests/verovio_oracle.rs`。製品コードには入れない。
- CI（`.github/workflows/ci.yml`）は Linux で `pip install --target $RUNNER_TEMP/verovio-pkg verovio==6.5.0` を
  実行し、`KSS_VEROVIO_DIR=$RUNNER_TEMP/verovio-pkg` を環境変数へ渡す。Windows ジョブではダウンロードせず、
  テスト側が明示スキップする。
- オラクルの役割: 往復した MusicXML を Verovio toolkit で `loadData` → `renderToSVG` → `getMEI` し、
  ページ数・SVG・MEI の存在を検証する。取得できない場合は `ORACLE_SKIPPED[...]`` として明示スキップする。
- MuseScore は任意: `KSS_MUSESCORE_CMD` が設定されたときだけ、往復 XML を `-o` で変換して検証する。
  設定がなければ `MUSESCORE_SKIP[...]` として明示スキップする。

### 8.4.4 検証

- `layout_golden`: 連符括弧・数字、リピート小節線、ヘアピン、全休符中央配置、複数声部の符幹・水平分離、
  歌詞・強弱の衝突回避、パートグループの括弧・グループ間スペーシングを含む。ゴールデンは
  `UPDATE_GOLDEN=1` で更新する。
- MusicXML 往復: 3 パート以上を含む 3 フィクスチャ（subset／multipart／part_groups）で、
  自前往復の意味同等と `<part-group>`・全休符・ヘアピンの保持を検証する。
- オラクル: 物理環境で `KSS_VEROVIO_DIR`（Verovio 6.5.0 展開先）を設定し、`verovio_oracle` テストを実行する。
  未設定時は明示スキップになる。

## 10. Bravuraフォント資産の記録

| 項目 | 内容 |
| :--- | :--- |
| フォント | Bravura 1.392（レイアウト計測表の `BRAVURA_METRICS_VERSION` = `SMuFL-1.4/Bravura-1.392-table` と同一版） |
| 本体 | [`assets/fonts/Bravura.otf`](../assets/fonts/Bravura.otf)（512,924 bytes、OpenType/CFF） |
| ライセンス本文 | [`assets/fonts/OFL.txt`](../assets/fonts/OFL.txt)、参考として [`assets/fonts/OFL-FAQ.txt`](../assets/fonts/OFL-FAQ.txt) も同梱 |
| ライセンス | SIL Open Font License 1.1（OFL 1.1）。Copyright © Steinberg Media Technologies GmbH（Reserved Font Name: "Bravura"） |
| 出典 | Steinberg 公式リポジトリ <https://github.com/steinbergmedia/bravura> のタグ `bravura-1.392`（`redist/otf/Bravura.otf`、`redist/OFL.txt`） |
| `Bravura.otf` SHA-256 | `dca2d90c88437a701b1c2e71fa54e76f9fa41d7deee935d74dc871ea66ecfdd2` |
| `OFL.txt` SHA-256 | `c24929be7028026a65ee8894da1e3c36d2a4ccce0548d9ba8ba64509f46319ee` |
| `OFL-FAQ.txt` SHA-256 | `2226f2d4aaa2fba54ebb26ff7f0256fb3d3b621e7714329a7de6f9429129a091` |

- **埋め込み**: `crates/kss-container-score/src/font.rs` が `include_bytes!` /
  `include_str!` で本体と OFL 本文を取り込むため、実行時のファイル配置に依存しない。
  ハッシュ定数（`BRAVURA_FONT_SHA256` / `BRAVURA_OFL_SHA256`）も同モジュールに置く。
- **登録タイミング**: 起動時に **Score プロファイルのみ**、`kss-app` の GUI 経路から
  GPUI テキストシステムへ登録する（DAW / Retro プロファイルでは登録しない）。
  さらに Canvas（`canvas.rs`）は描画前に未登録なら登録を試み、起動経路に依存しない。
- **描画**: 登録済みなら Canvas は実 Bravura グリフのみを描く（符頭の矩形オーバーレイは
  描かない）。フォントサイズは `PlacedGlyph.em_px`（= staff space × 4、SMuFL の
  1 em = 4 staff spaces）を使い、原点は配置済みグリフの左端・ベースラインに置くため、
  `kss-score-layout` の計測表（advance / bbox）と整合する。未登録・登録失敗時は
  panic せず、符頭だけ矩形で代替するフォールバックになる。
- **OFL 表記**: アプリのライセンス表記には `assets/fonts/OFL.txt` の本文と上記出典を
  用いる。本リポジトリ自体のライセンス（Apache-2.0、`Cargo.toml` の `license`）とは別に、
  Bravura フォントソフトウェアのみが OFL 1.1 の対象である。

## 11. T21 実装状況（譜面入力・パート編集UX）

### 11.1 キーボード音符入力（`crates/kss-container-score/src/key_input.rs`）

- GPUI 非依存の純粋関数 `map_score_key(key, modifiers)` がキー解釈を担い、状態側の
  `handle_score_key` / `apply_key_action` が適用する。単体テストで割り当てを検証する。
- 音符入力モード（ツールバー「音符入力」ボタンまたは `n` キーで ON、Escape で OFF）では
  `a`〜`g` で現在のオクターブ・音価・付点で音符を入力する（Shift で ♯、Alt で ♭ をその入力に付ける）。
  `r` で休符、`1`〜`6` で音価（全・2分・4分・8分・16分・32分）、`.` で付点切替、
  `,` / Shift+`.` で入力オクターブを下げる／上げる。
- モードによらず `t` で選択音符のタイ、`s` で選択範囲のスラー開始／終了、↑/↓ で選択音符群の
  音高を段階単位、Alt+↑/↓ で半音単位、←/→ で前後の音符を選択できる（ツールバーにも同等のボタンがある）。
- 歌詞 IME 中（状態の `lyric_input` が有効、または GPUI 側でテキスト入力にフォーカス中）は
  キーボード音符入力を一切処理しないため、IME 変換と衝突しない。Ctrl/Cmd 修飾のキーは
  従来どおり GPUI アクション（コピー／ペースト／削除／Undo 等）へ委譲する。
- タイ: 選択音符のタイ開始を切り替え、ON のときは終端に続く同一音高の直後音符（小節跨ぎ可）へ
  タイ終了を付ける。スラー: 選択範囲の最初と最後に開始／終了を付け、外すときは両方を外す（番号は 1 固定）。

### 11.2 複数選択と縦ドラッグ

- 複数選択: Shift+クリック（選択トグル）、空き場所ドラッグによる矩形選択（`viewport::hit_test_notes_in_rect`）、
  範囲選択（`select_range_to`）に対応。選択は primary 1 件と複数集合を併せて持ち、Canvas は全件をハイライトする。
- 複数選択への一括操作はいずれも 1 回の Undo/Redo 単位（`ScoreCommand::Batch`）:
  削除、コピー／ペースト（相対配置を保持し貼付け先が範囲外なら無変更でエラー）、横 nudge、
  音高の段階 nudge と半音移調（MIDI 21..=108 の外へ出る音符はその場に残す）。
- 縦ドラッグ: 音符ドラッグ中にページ座標 y を primary 音符の符頭位置と比べ
  `staff_space/2` で段階換算し、選択中の全音符へ同じ段階を適用する（`drag_selected_to_page_y`）。
  横ドラッグと合わせて移動イベントごとに適用されるため、1 回のドラッグが複数履歴エントリになり得る。

### 11.3 パート編集（名前・略称・並べ替え）

- モデル: `Score` がパートの表示順 `part_order` を保持し、`parts()` はこの順で返す。
  `ScoreCommand::ReorderParts`（全体順列の検証つき）が Undo/Redo 対象で、パート削除の Undo も元の位置を復元する。
  プロジェクト JSON（score 版 1 のまま任意フィールド `part_order`）と MusicXML の part-list 順・
  レイアウト順はこの順序に従う。旧 JSON では `parts` 配列順が順序になる。
- 状態: `move_part` / `move_part_up` / `move_part_down`（アクティブパート版もあり）。
- UI: パート一覧行をクリックするとアクティブパートが切り替わり名前・略称欄へ反映される。
  名前・略称欄と「名前適用」ボタンで反映し（略称が空欄なら略称なし）、「パート上へ／下へ」で並べ替える。

### 11.4 MusicXML 取込警告の表示

- `ScoreEditorState::import_warning_lines()` が `ImportReport.unsupported_elements` と `warnings` を
  UI 表示行（「未対応要素（取込時に保持されません）: ...」「取込警告: ...」）へまとめ、
  譜面パネルの状態行として常時表示する（取込後の再取込で警告が無ければ消える）。

### 11.5 T21 の残課題

- キーボードでの和音入力（コード音の追加）は未実装。音符挿入先のスタッフ／声部は現在の入力対象に従う。
- 矩形選択中の矩形そのものは Canvas に描かず、選択結果（ハイライト）のみで示す。
- スラーは番号 1 固定で開始／終了の対のみ。タイは同一音高の直後音符のみで、跨スタッフ連動はない。
- パートグループの範囲が非連続になる並べ替え（グループ内パートの飛ばし）の検証・警告はない
  （書き出しは範囲解決できるグループのみを出す従来仕様のまま）。
- Wayland 実機でのキー入力・Shift クリック・矩形／縦ドラッグ・OS IME の手動確認は未実施
  （headless の状態遷移と GPUI ケーブル配線のテストまで）。
- `<part-group>` の入れ子合成、空スタッフの非表示、パート別 MIDI チャネル割当は引き続き後続範囲（§9）。

### 11.6 T21 の検証確定（T26）

- 事前検証（T21 実装時点、全 211 テスト）: キーボード音符入力（`key_input` 単体テストと
  `score_e2e::keyboard_note_input_mode_durations_rest_and_lyric_guard`）、タイ／スラー、
  矩形複数選択と一括操作・縦ドラッグ（`score_e2e::multi_selection_rect_nudge_pitch_drag_delete_copy_paste`）、
  パート名・略称・並べ替えと MusicXML／プロジェクト順（`score_e2e::part_reorder_rename_and_musicxml_and_project_order`）、
  取込警告表示（`score_e2e::import_unsupported_elements_are_visible_in_state`）を確認。
- シェル経路: `kss-app/tests/score_profile.rs` の 6 テストで、プロファイル分離、マニフェストコマンド
  （入力モード・パート並べ替え・音高・タイ・スラー）、3 パート MusicXML 往復、シェル再生カーソルを確認。
- Score スモーク（`KSS_AUDIO_OUTPUT=null cargo run -p kss-app -- --smoke --profile score`）:
  `initialized=[score-editor] assets=[bravura-font,score-layout]` で新規→音符入力／編集→Undo/Redo→
  再生カーソル→MusicXML 書出／再取込→プロジェクト往復が通り、`has_error=false`。
- 互換オラクル: `KSS_VEROVIO_DIR=<verovio==6.5.0 展開先>` で
  `cargo test -p kss-score-xml --test verovio_oracle` を実行し、subset／multipart／part_groups の
  3 フィクスチャが Verovio で load→SVG／MEI 検証まで通ることを確認（未設定時は理由付きスキップ）。
- 全テスト: `cargo test --workspace` が成功（T25 検証追加後の全件、失敗 0）。
- 手動確認に残す項目は §11.5 の Wayland 実機でのキー入力・Shift クリック・矩形／縦ドラッグ・OS IME。
