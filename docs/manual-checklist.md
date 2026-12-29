# 手動検証チェックリスト

[README](../README.md) / [配布](distribution.md) / [パフォーマンス](performance.md)

自動テスト（`cargo test --workspace`、スモーク、ヘッドレス Wayland スクリーンショット、性能ベースライン）では代替できない項目です。リリース前に該当環境で確認し、`dist/` の成果物やスクリーンショットと一緒に記録してください。

## Linux / Wayland 実機

- [ ] Wayland セッションで GUI が起動し、DAW / Score のプロファイルへ切り替えられる（`--profile retro` は DAW 互換エイリアスとして統合 DAW を開く。Retro タブは表示されない）
- [ ] `WAYLAND_DISPLAY` 未設定時は理由を表示して終了する（X11 フォールバックしない）
- [ ] マウス操作: 譜面の音符選択・ドラッグ（音高変更）、DAW タイムラインのリージョン移動・トリム、マウスホイールでのスクロール／ズーム
- [ ] キーボード操作: 音符入力モード、画面鍵盤、ショートカット（Undo/Redo 等）
- [ ] IME: 歌詞入力で日本語 IME の変換が通り、確定テキストが譜面へ入る
- [ ] ファイルダイアログ: WAV / MusicXML / プロジェクト（`.kssproj`）の開く・保存（Wayland は portal 経由）
- [ ] マルチモニタ / HiDPI: ウィンドウが画面比率に収まり、文字・譜面が滲まない

### 譜面入力・パート編集UXの検証確定（T26）

自動確認は headless 状態・シェル・スモーク・オラクルまでであり、Wayland 実機でのキー入力・
Shift クリック・矩形／縦ドラッグ・OS IME の操作感は上記の手動項目で確認します。

| 手順 | コマンド | 確認内容 |
| :--- | :--- | :--- |
| 譜面コンテナ E2E | `cargo test -p kss-container-score --test score_e2e` | キーボード音符入力（モード／音価／付点／休符／IME ガード）、タイ・スラー、矩形複数選択と一括 nudge／削除／コピー／ペースト／縦ドラッグ音高、パート名・略称・並べ替えと MusicXML／プロジェクト順、取込警告表示 |
| Score シェル E2E | `cargo test -p kss-app --test score_profile` | マニフェストコマンド経由の入力モード・パート並べ替え・音高／タイ／スラー、3 パート MusicXML 往復、譜面資産のプロファイル分離 |
| Score スモーク | `KSS_AUDIO_OUTPUT=null cargo run -p kss-app -- --smoke --profile score` | `initialized=[score-editor] assets=[bravura-font,score-layout]`、新規→入力／編集→Undo／Redo→再生カーソル→MusicXML 書出／再取込→プロジェクト往復、`has_error=false` |
| Verovio オラクル | `KSS_VEROVIO_DIR=... cargo test -p kss-score-xml --test verovio_oracle -- --nocapture` | subset／multipart／part_groups の往復を Verovio 6.5.0 で load→SVG／MEI 検証。未設定時は `ORACLE_SKIPPED` で明示スキップ |
| 全ワークスペース | `cargo test --workspace` | T21 実装時点の事前検証（211 件）に T25 検証分を加えた全テストが失敗 0 で成功 |

## オーディオ実機

- [ ] 実出力デバイスで統合 DAW / Score / 音声編集の再生が聞こえ、停止・シーク時にクリック音が無い
- [ ] 画面鍵盤と外部 MIDI デバイス（接続可能な場合）の両方で試聴音が鳴る。MIDI デバイスが無い環境では状態表示のみで起動が継続する
- [ ] 実 `sfizz_render` / `sfizz.clap`＋`kss-clap-worker` で SFZ 音が聞こえる（環境変数 `KSS_SFIZZ_RENDER` / `KSS_SFIZZ_CLAP` / `KSS_CLAP_WORKER`）。無い環境では明示エラー／理由付きスキップになる
- [ ] 長時間再生しても音切れ・ジッターが目立たない（可能なら性能ベースラインの生ログも保存）

### リアルタイム音声＋MIDI／画面鍵盤の検証確定（T24）

自動で確定できる範囲と、手動でしか確認できない範囲を分ける。自動確認は「コールバックがリングを実時間で消費した」「フェード経路でエラーが立たなかった」「ノートがポンプへ届いた」までであり、**聞こえること・クリック音が無いこと自体は自動では証明できない**ため、上記の聴感チェックは未チェックのまま残す。

| 手順 | コマンド | 確認内容 |
| :--- | :--- | :--- |
| cpal 実機（再生／シーク／ループ／差し替え／MIDI 試聴／停止） | `cargo test -p kss-audio-output -- --ignored` | 既定デバイスを開き、位置進行・各フェード経路・MIDI バイト列→試聴・停止位置固定を一巡し `has_error` が立たないこと |
| 画面鍵盤→実機 cpal | `cargo test -p kss-app --test realtime_keyboard -- --ignored` | DAW 画面鍵盤の押下／離しが実出力のポンプへ届くこと |
| スモーク全プロファイル（実機） | `KSS_AUDIO_OUTPUT=cpal cargo run -p kss-app -- --smoke --profile daw\|score\|retro` | `kind=cpal:...` で再生位置が進み、鍵盤試聴が届き、`has_error=false` であること。`cpal` 明示時に Null へ落ちたら失敗する |
| スモーク（デバイス不在想定） | `KSS_AUDIO_OUTPUT=null cargo run -p kss-app -- --smoke --profile daw\|score\|retro` | 従来どおり Null 経路で継続できること |

外部 MIDI は、上記スモーク／テストの状態ラベル（`midi:...` 接続中、または理由付きの不在表示）までを確認し、物理キーボードでの発音・聴感は上記の手動項目で確認する。

### 実 SFZ CLAP ワーカー＋Retro パターンの検証確定（T25）

自動確認は「実 `sfizz.clap` を別プロセスでロードして非無音の波形が得られた」「状態バイト列を保存して復元レンダが一致した」「ワーカーの異常終了がホストを巻き込まず明示エラーになった」「Retro 16 ステップパターンの編集・保存・CLAP 試聴が通った」までです。**その音が実際に聞こえること・音色の主観評価は自動では証明できない**ため、聴感は上記の手動項目で確認します。

準備（Linux）: `native/clap-worker/build.sh` でワーカーをビルドし、`sfizz.clap` / `sfizz_render` を sfizz 配布物から取得して環境変数で指定します（`KSS_CLAP_WORKER` は既定でカレントの `native/clap-worker/kss-clap-worker` も探索）。

| 手順 | コマンド | 確認内容 |
| :--- | :--- | :--- |
| 実 `sfizz.clap` 統合（非無音／状態復元／統一経路／不正 SFZ） | `KSS_SFIZZ_CLAP=.../sfizz.clap KSS_CLAP_WORKER=.../kss-clap-worker cargo test -p kss-engine --test sfz_clap_integration -- --nocapture` | 非無音レンダ（peak > 0.01）、状態保存→復元レンダの波形一致、統一経路で CLAP 優先、不正 SFZ 後もホスト生存。明示環境変数が解決できなければ SKIP せず失敗する |
| CLAP クラッシュ隔離・フォールバック | `KSS_SFIZZ_RENDER=.../sfizz_render cargo test -p kss-engine --lib sfz::tests -- --nocapture` と上記統合テスト | `/bin/false` と実ワーカー `KSS_CLAP_WORKER_CRASH=1`（abort）が `SfzRenderFailed` の明示エラーになり、ホストは生存。`sfizz_render` があればそちらへフォールバックし非無音 |
| Retro 16 ステップパターン＋実 SFZ 試聴 | `KSS_SFIZZ_CLAP=.../sfizz.clap KSS_CLAP_WORKER=.../kss-clap-worker KSS_SFIZZ_RENDER=.../sfizz_render cargo test -p kss-app --test retro_profile -- --nocapture` | パターン編集・Undo/Redo・v2 保存復元、パターン試聴が非無音で CLAP バックエンドを選択し状態を保存 |
| パターン変換単体 | `cargo test -p kss-container-daw pattern` と `cargo test -p kss-container-retro` | 16 ステップの範囲検査、MIDI イベント列・ライブスケジュール変換、Undo/Redo（実装は daw::pattern、retro は互換エイリアス） |
| Retro スモーク（実 SFZ） | `KSS_AUDIO_OUTPUT=null KSS_SFIZZ_CLAP=.../sfizz.clap KSS_CLAP_WORKER=.../kss-clap-worker KSS_SFIZZ_RENDER=.../sfizz_render cargo run -p kss-app -- --smoke --profile retro` | パターン編集/Undo/Redo、SFZ レンダ非無音、パターン試聴が `CLAP worker` ラベルで非無音、v2 永続化往復。明示環境変数が未解決なら失敗 |
| 依存なし環境 | 上記から `KSS_SFIZZ_*` を外して実行 | `sfizz.clap`/`kss-clap-worker`/`sfizz_render` が無い場合は理由付き SKIP で、テスト自体は壊れない |

## 音MAD 音声 MVP（T51 / T52）の確認

自動確認と、実オーディオ・実 ffmpeg・実 GUI でしか確認できない手動項目を分けます。仕様は [音MAD 音声 MVP 仕様](mad-audio-spec.md)、決定は [ADR-0012](decisions/0012-mad-audio-support.md)、設計は [architecture §8.6](architecture.md#86-音mad-音声-mvpt51) / [design-system §7.3](design-system.md#73-t51-音mad-パネル実装済みと残課題) を参照してください。

### 自動テスト・スモーク

| 手順 | コマンド | 確認内容 |
| :--- | :--- | :--- |
| DSP・デコード単体 | `cargo test -p kss-engine --lib mad_dsp -- --nocapture` | 線形補間リサンプラ、varispeed、固定 OLA の長さ・非無音・決定性、ピッチシフト長保持、フェード→正規化→ゲイン順序、スライス抽出／リバース、シグネチャ判定と WAV 内蔵デコード、不正な `KSS_FFMPEG` の `PATH` 非フォールバック。ffmpeg がある場合のみ圧縮デコード（無ければ理由付きスキップ） |
| モデル・JSON・レンダリング | `cargo test -p kss-mad` | 既定状態、スライス追加／更新／削除と参照解除の原子的復元、分割、失敗時不変、Redo 破棄、履歴上限、JSON 往復・検証、スライスのバイト一致・パイプライン順序・チャンネル変換、パターンのサンプル位置／velocity／ループ／末尾切り捨て／空パターン無音、PCM16 WAV の原子的書出と決定性 |
| DAW 統合 | `cargo test -p kss-container-daw --test mad_integration` | 非破壊 `MediaStore` 登録とメタデータ、取込失敗時の状態・メディア不変、波形ピーク、自動スライスと 1 履歴 Undo、全無音エラー、編集・参照復元・分割、レンダ／書出、`daw_settings.mad` の復元と不正時の原子性 |
| シェル統合 | `cargo test -p kss-app --test mad_shell` | MAD API、Score プロファイルで MAD 状態なし、スライス／パッド／パターン／BPM／分割と Undo/Redo、コマンド `mad.pattern_toggle` / `mad.undo` / `mad.redo`、WAV 書出のバイト一致・既存ファイル保護、試聴接続／編集リフレッシュ維持、v2 往復・`mad` 欠落／`null`・不正拒否・v1 保持、未保存指紋 |
| UI 補助ロジック | `cargo test -p kss-app --lib mad_ui` | 数値入力パーサと範囲、波形ヒットテスト、分割位置、パラメータ要約、reduced-motion 時間、メッセージ／エラー振り分け |
| DAW スモーク | `KSS_AUDIO_OUTPUT=null cargo run -p kss-app -- --smoke --profile daw` | `run_mad_smoke` の WAV 取込→ピーク→編集→Undo/Redo→レンダ／WAV 書出→Null 出力でのスライス／パターン試聴→プロジェクト往復が成功し、`mad ok: ...` が表示される |
| 全ワークスペース回帰 | `cargo test --workspace` | 既存コンテナ・UI・プロジェクトテストを含め失敗 0 |

### 手動チェック（GUI・実オーディオ・任意 ffmpeg）

- [ ] DAW プロファイル（`--profile daw`、旧 `--profile retro` も同じ）を起動すると Center タブに **音MAD**（`daw-mad`）が表示され、タイムライン／音声波形／ピアノロール／パターン／SFZ の後に並ぶ。Score プロファイルには表示されない。パネル内に動画・映像・プレビュー画面が無い
- [ ] 音声未読込の空状態（`empty_state`）で「音声を読込」「自動スライス」が表示され、BPM は既定 120.0、8 パッドは空、16 ステップはすべて OFF
- [ ] WAV を「音声を読込」から取り込むと、スライス一覧に全区間スライス（ID `s1`）が追加され、波形ピーク・選択範囲・尺・パラメータ要約が表示される。取り込んだ WAV はタイムラインに自動追加されないが、プロジェクト保存で埋め込まれる
- [ ] 「自動スライス」で有音区間が新しいスライスとして追加され（名前 `...#1`, `...#2`）、先頭が選択される。Undo 1 回で追加分だけが消え、Redo で戻る。全無音 WAV ではエラーカードが表示され、スライス・履歴が変わらない
- [ ] スライス一覧で行を選択し、波形クリックで範囲内のスライスが選択・分割位置が保持される。インスペクタの範囲・ピッチ・ストレッチ・ゲイン・フェード入力（Enter/Blur 確定）と ± ボタン、リバース／正規化、途中で分割、削除が動く。削除で参照パッド／ステップが解除され、Undo で参照ごと復元される
- [ ] 8 パッドの通常クリックで割当スライスが試聴される（空パッドはメッセージのみ）。選択スライスを Shift+クリックで割当でき、割当済み表示になる。パッド解除は UI ボタン無し（API のみ）で、スライス削除時は空になる
- [ ] 16 ステップのセルクリックで選択と ON/OFF が切り替わり、ON 時にスライス未設定なら選択中スライスが割り当てられる。ステップ編集エディタでスライスチップ／クリア、ピッチ ±／入力、ベロシティ ±／入力、ステップクリア、パターンクリアが動く。BPM 入力（20.0〜400.0）が反映される
- [ ] Undo/Redo ボタンと、MAD パネルにフォーカスがある状態の `Ctrl+Z` / `Ctrl+Shift+Z` が MAD 履歴へ効く（DAW 全体の履歴と独立）。履歴は最大 128 件で新規編集後に Redo が破棄される
- [ ] 「試聴」で選択スライス（未選択ならパターン 1 ループ）が実オーディオ出力から聞こえ、パッド／パターンでも音が重なって聞こえる。試聴中の編集リフレッシュで音源が通常再生へ差し替わらず、「停止」で即時停止しクリック音が目立たない
- [ ] 「WAV 書出」でループ回数（既定 1、1..=64）と保存先を指定すると PCM16 ステレオ WAV が書かれ、空パターンでは無音 WAV になる。不正なループ回数（0/65/非数値）ではダイアログを開かずエラーカード。既存ファイルがある状態で失敗しても壊れない。WAV 入力のみの同一設定で 2 回書出してバイト一致する
- [ ] **ffmpeg 不在時のエラー:** `ffmpeg` を PATH に含めない／`KSS_FFMPEG` を未設定にした環境で DAW を起動する。ツールバーの `mad-ffmpeg-status` に「MP3/FLAC/OGG/M4A は ffmpeg が必要です。WAV は利用できます」が表示され、WAV の取込・編集・試聴・WAV 書出はすべて成功する。MP3/FLAC/OGG/M4A を「音声を読込」で選ぶと ffmpeg unavailable の明示エラーが `error_card` に表示され、スライス・履歴・未保存状態が変わらない
- [ ] **不正 `KSS_FFMPEG`:** `KSS_FFMPEG` に存在しないファイル（例: 相対の `./no-such-ffmpeg`）を設定し、PATH に ffmpeg がある状態でも MP3/FLAC/OGG/M4A 取込が `PATH` へフォールバックせず明示エラーになる（`KSS_FFMPEG` が不正である旨が分かる）
- [ ] **任意 ffmpeg あり:** 利用者環境の ffmpeg を `KSS_FFMPEG` または PATH で利用可能にすると、`mad-ffmpeg-status` に検出パスが表示される。利用可能な範囲の MP3/FLAC/OGG/M4A を取り込み、WAV と同様に編集・試聴・書出できる。同じ ffmpeg なら反復書出が一致し、別版では PCM が異なり得ることを理解する
- [ ] プロジェクト保存→再読込でスライス・パッド・16 ステップ・`selected_step`・BPM が復元され、Undo/Redo 履歴は空になる。`selected_slice` は保存されない。v2 で `daw_settings.mad` が欠落／`null` のプロジェクトは空の MAD 状態になる。v1 プロジェクトでは現在の MAD 状態が保持される
- [ ] 不正な `daw_settings.mad`（未知 `version`、`velocity: 0`、存在しないスライス参照、`on: true` かつ `slice: null` 等）を含むプロジェクト読込は全体が失敗し、エラーカードが表示され、現在の編集・MAD 状態・未保存指紋が変わらない。`retro_settings.mad` だけを持つ旧プロジェクトは互換読込され、`daw_settings.mad` と競合した場合は DAW 側が優先され警告が表示される
- [ ] プロジェクト読込自体では圧縮メディアを再デコードしない。読込後に ffmpeg 不在のまま圧縮メディアのスライスを試聴／波形表示／書出／スプリットすると、その操作だけが明示エラーになり編集状態は保持される
- [ ] 大容量 WAV や長いパターン（最大 64 ループ）で取込・自動スライス・試聴・WAV 書出の待ち時間を確認し、UI が同期処理で待つ間も状態が壊れないことを確認する（背景ジョブ化は未実装の残課題）
- [ ] Windows 実機（配布 ZIP）で DAW の音MAD タブ、WAV 取込、任意 ffmpeg（`KSS_FFMPEG`／PATH）の有無による上記エラー分岐、WAV 書出を確認する（Linux ローカル環境では未検証）

## 実アプリ視覚レビュー修正（T30）の確認

| 手順 | 結果/確認内容 |
| :--- | :--- |
| 実アプリ 976×1040 スクリーンショット（niri, `KSS_AUDIO_OUTPUT=null`） | daw/score/retro（retro は DAW 互換エイリアス）を起動し `niri msg action screenshot-window` で `design/app-shots2/app-{daw,score,retro}.png` を再取得（ローカル gitignored）。 |
| Score 可読性 | 4 小節がページ幅へ水平展開され、五線・ト音記号/ヘ音記号・4/4・小節線・小節番号・パートレールが読める。Bravura OTF アウトライン描画と幅フィットを確認。 |
| DAW タイムライン | 中央既定タブ=タイムライン、下部既定タブ=画面鍵盤。デモ音源「Demo Tone.wav」のリージョン枠・実波形ピーク・ルーラー・再生線、構造化リージョンカードを確認。 |
| 共通/Retro/鍵盤 | トップバー右端クリップなし、保存済み緑ピル、アイコントランスポート、SFZ パスバー、16 ステップパッド（番号/音名/ベロシティ/ON-OFF/選択）、ビット低減状態と操作ラベルの一致、15 白鍵＋10 黒鍵の連続形状と全白鍵ラベルを確認。 |
| 自動検証 | `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`、daw/score/retro（互換エイリアス）のスモーク、Markdown 内部リンク検査 0 件。 |

## T42 UI/Score 残課題＋VST3 Inspector 仕上げの確認

| 手順 | 確認内容 |
| :--- | :--- |
| Score ファイル▾ | メニューを開き、外側クリック／`Esc` で閉じる。ファイルボタン再クリックでも閉じる。アイテム操作・MusicXML/プロジェクト開保存のショートカットが従来どおり |
| Score パートモード | Part モードで `↑`/`↓` によりパート一覧選択が移動し、端でクランプ、一覧スクロールと名前/略称入力欄が追従。Alt/Ctrl/Shift 付きは既存操作のまま |
| Score 入力ドック | 2 行目の音名 C〜B/F♯・タイ・スラー・歌詞入力が控えめなボタン面＋hover/press を持ち、既存 ID/動作不変 |
| モーション/フォーカス | バナー/進捗/Score ファイルバー/ドック/VST3 コンテンツのアニメーション（120/200/200/300ms）。focus ring は 2px accent＋BoxShadow。OS/GPUI の reduced-motion で即時になることを確認 |
| DAW 見た目 | 波形がリージョン縦中央で対称、Piano Roll 0 件時に空状態メッセージ、Score 再生カーソルが小節頭クレフ/拍子グリフ右端＋staff_space（8px）の後ろから開始し、音符がある場合は音符位置優先（座標テスト）
| DAW タイムライン | 空トラック（Piano Roll 等）のレーンに「ピアノロールにノートがありません」等の空状態メッセージが通常画面で表示される |
| VST3 Inspector | プログラム/プリセットがパラメータ一覧より上、パラメータ名が ellipsis、カード余白/スクロールバー視認性、パス選択ダイアログ待機中に busy/progress 表示。params 一覧スクロール維持 |
| 自動テスト | `cargo test -p kss-app --lib t42_tests`、`cargo test -p kss-app --test score_profile score_part_keyboard`、`cargo test -p kss-ui`（motion/progress）、既存 `vst3_ui`/`vst3_integration` を含む全 workspace テスト |
| 必須検証/撮影 | 指定 env で fmt/clippy/test/smoke/Markdown リンク、最新ビルドで `design/app-shots2/app-{daw,score,retro}.png` と `app-daw-vst3.png` を再取得 |

## VST3 UI 仕上げ（T41）の確認

| 手順 | コマンド/操作 | 確認内容 |
| :--- | :--- | :--- |
| ヘッドレス統合テスト | `cargo test -p kss-app --test vst3_ui -- --nocapture`（`KSS_VST3_PLUGIN`/`KSS_VST3_WORKER`/`DISPLAY=:0`） | 実 sfizz.vst3 で params 2625 件列挙・設定、program lists 16/2048 選択、プリセット保存→状態 bytes 読込→削除、破損 JSON エラー保持、実 X11 エディタ開閉（window id）、DISPLAY 未設定エラー、v2 往復、`.so` 正規化。env 未設定は SKIP |
| プリセット単体 | `cargo test -p kss-app --lib preset` | `KSS_PRESET_DIR`/XDG/HOME 解決順、保存/更新/削除、破損ファイルの非上書き |
| 必須回帰 | fmt / clippy / test --workspace / vst3_integration / smoke 3 プロファイル | 全成功（`--profile retro` は requested=retro effective=daw） |
| DAW スモーク | `KSS_AUDIO_OUTPUT=null cargo run -q -p kss-app -- --smoke --profile daw` | `vst3 ok: ... params=2625 display=(-20.4 dB) programs=(lists=16 programs=2048 ...) preset=(...) editor=(open window=0x... / closed) live_peak/restored_peak`。DISPLAY 未設定は editor skipped、env 未設定は vst3 skipped |
| OS 選択 | プラグインタブで「参照...」 | キャンセルで状態/パス維持、`.vst3` バンドル/ディレクトリ選択でロード、内部 `.so` 選択で祖先 `.vst3` へ正規化。不存在/worker 不在は error_card |
| パラメータ UI | VST3 ロード後 | 検索フィルタで絞り込み、最大 48 件表示＋208px スクロール、行クリックで選択→−/＋/数値（0.0〜1.0）/適用、`parameter_string` 更新、PGM/BYP は「特殊」ボタン。2625 件でも過重でない |
| プログラム | パラメータ下部 | sfizz は 16 lists / 2048 programs、前/次リスト、番号入力＋読込。program list 非対応は明示 |
| プリセット | プリセット名入力＋保存 | `KSS_PRESET_DIR` の `presets.json` に保存（plugin_id/name/format/state_base64/created_at）、一覧読込/削除。破損ファイルは error_card で既存状態保持 |
| エディタ | プラグインカード「エディタを開く」 | X11/XWayland の別ウィンドウが開き window id を表示、「閉じる」で閉じる。`DISPLAY` 未設定は error_card。プロファイル切替/削除/アプリ終了で自動クローズ。Wayland ネイティブは非対応 |
| 視覚検証 | niri 976×1040 | `design/app-shots2/app-daw-vst3.png` で参照ボタン/検索/パラメータ一覧/VST3 カードが崩れない。`app-{daw,score,retro}.png` 回帰 |

## VST3 プラグイン UI 統合（T38）の確認

| 手順 | コマンド/操作 | 確認内容 |
| :--- | :--- | :--- |
| VST3 実装単体 | `cargo test -p kss-plugin-host --test vst3_integration` | 実 `sfizz.vst3` の非無音、状態復元、クラッシュ隔離、PDC/latency。`KSS_VST3_PLUGIN`/`KSS_VST3_WORKER` 未設定は理由付きスキップ |
| アプリ/プロジェクト VST3 | `cargo test -p kss-app --test project_file vst3 -- --nocapture` | パス入力（空欄・不存在）エラー、破損 Base64 で編集保持、実 sfizz.vst3 のロード→パラメータ `0`→状態保存→v2 往復→非無音レンダ（live/restoredピーク）。env未設定は SKIP |
| DAW スモーク | `KSS_AUDIO_OUTPUT=null cargo run -q -p kss-app -- --smoke --profile daw` | 実 VST3 ロード、format=VST3、`param key=0`、状態保存 2 件、`live_peak`/`restored_peak` > 0.001、v2 チェーン復元、最後を削除。env未設定は `[kss-smoke] vst3 skipped: ...` |
| 既存回帰 | 同 `--smoke --profile score` / `--profile retro` | Score/T37 互換（`requested=retro effective=daw`）が壊れない |
| 実アプリ UI（niri） | `KSS_VST3_PLUGIN=... KSS_VST3_AUTOLOAD=1 KSS_AUDIO_OUTPUT=null ./target/debug/kernel-sound-studio --profile daw` | プラグインタブが先頭になり、パス入力＋「VST3を読込」、sfizz vst3 のカード（VST3 バッジ/名前/ID/パス/レイテンシ/状態 bytes）、パラメータ欄＋適用、状態保存／復旧／最後を削除、SFZ 欄が 976×1040 で崩れず表示される。`design/app-shots2/app-daw-vst3.png` に保存 |
| 手動ロード | 通常起動（AUTOLOADなし）でプラグインタブ | パスを実際に入力して「VST3を読込」を押し、空欄/不存在/worker不在で error_card、成功でカード追加を確認。OSファイル選択は未実装（残課題） |
| 配布 | `scripts/package.sh linux`（VST3 worker 存在時） | `kss-vst3-worker` と `licenses/VST3-SDK-MIT.txt` がアーカイブに含まれる。未存在は SKIP 表示 |
| 既知残課題 | [design-system §7](design-system.md) / [ADR-0011](decisions/0011-vst3-sdk-worker-license.md) | IPlugView GUI エディタ、パラメータ列挙/プリセット UI、OS パス選択、Windows ワーカー（macOS は対象外）、他社 VST3 検証 |

## DAW＋Retro 統合（T37）の確認

| 手順 | コマンド/操作 | 確認内容 |
| :--- | :--- | :--- |
| 統合状態/コンテナ単体 | `cargo test -p kss-container-daw` / `cargo test -p kss-container-retro` | 単一 `DawState` がパターン・SFZ・ビット低減（既定 8bit/24kHz）・MIDI ノートを共有。`RetroState`/`RetroContainer` はエイリアスで別状態なし |
| マニフェスト/プロファイル | `cargo test -p kss-container-api --test host_integration` | `ProfileId::ALL = [DAW, Score]`、Retro は `canonical() == Daw`、DAW パネルに `daw-pattern`/`daw-timeline`/`daw-keyboard`、コマンドに `retro.*` と `daw.pattern_*`、`retro-keyboard` なし |
| プロジェクト統合 | `cargo test -p kss-app --test project_file` | `daw_document` + `daw_settings.pattern`（`selected_step` 含む）の保存、`retro_document`/`retro_settings` は null、旧 v2 Retro スロット移行、DAW/Retro 両ドキュメントの MIDI ノート統合マージ、タイムライン+ノート+パターン+SFZ+ビット低減の同時往復 |
| スモーク（統合 DAW/互換） | `KSS_AUDIO_OUTPUT=null cargo run -q -p kss-app -- --smoke --profile daw` / `--profile score` / `--profile retro` | すべて成功。`--profile retro` は `profile=daw requested=retro effective=daw` を出力し、初期化は `audio-editor,daw-editor`。DAW/Retro 両方のパターン・SFZ・ビット低減・プロジェクト手順が同一状態で通る |
| 実アプリ GUI（niri） | `KSS_AUDIO_OUTPUT=null ./target/debug/kernel-sound-studio --profile daw`（および `--profile retro`） | プロファイルタブは DAW / Score の 2 つ。DAW の Center タブに「パターン / SFZ」があり、SFZ バー・16 ステップパッド・ビット低減状態が見える。鍵盤は `daw-keyboard` のみで重複なし。`--profile retro` でも同じ DAW ワークスペースが開く |
| スクリーンショット | `niri msg action screenshot-window` | `design/app-shots2/app-{daw,score,retro}.png`（976×1040）。`app-daw.png` と `app-retro.png` が統合 DAW（プロファイル表示 DAW、タブ 2 件）であること |
| 既知制約確認 | [design-system §7](design-system.md) / [project-format](project-format.md) | T36 VST3 レコード形式は保存・復元維持、GUI 統合は T38。旧 v2 両ドキュメントは MIDI ノート統合＋警告、設定競合は DAW 優先 |

## 譜面作成 UI/UX 再設計（T34）の確認

| 手順 | 操作 | 確認内容 |
| :--- | :--- | :--- |
| 既定モード | `--profile score` 起動直後 | 上部 48px コマンドバー、モード「入力」が accent 選択。左「新規 4/8/16 小節」、中央 mode、右「ファイル ▾」＋前/次ページ・追従・−/＋が 1 行に収まる（976×1040） |
| 空譜面ヒント | 音符 0 件で起動 | キャンバス直上に「最初の音符を置いてみましょう」＋`n / a–g / r / 1–6 / クリック` ヒント＋「音符を追加」「MusicXMLを開く」。音符追加またはエラーで非表示になる |
| 入力モード | `score-mode-input` | キャンバス直下ドックに音価（全/2分/4分/8分/16分）・付点・休符・音符入力 ON/OFF・音名 C D E F G A B F♯・タイ・スラー・歌詞入力・音符/休符追加。選択状態と右端の状態サマリが一致し、キャンバス操作を覆わない |
| 編集モード | `score-mode-edit` | `選択なし` 時はコピー/削除/移動/音高/タイ/スラーが disabled（破線＋muted）、ヒント表示。選択後は `N音選択` と accent 表示に変わり、コピー/貼付け/削除/←→移動/音高↑↓/タイ/スラー/選択←→/小節追加・削除が使える |
| パートモード | `score-mode-part` | 左 196px レールにパート一覧（スクロール）、パート追加/削除、上へ/下へ/次パート、上段/下段、小節追加/削除、パート名・略称入力＋明確な「適用」ボタン、歌詞入力。選択行は accent_soft＋accent、入力/編集ではレールが隠れ譜面が広がる |
| ファイル | `score-file-menu` | `MusicXMLを開く/保存`、`プロジェクトを開く/保存` がポップオーバーに集約され、再クリックで閉じる。既存コマンド/スモーク経路は不変 |
| 既存互換 | 手動 + smoke | `n`, a–g, r, 1–6, `.`, t, s, arrows, Delete, Ctrl+C/V, PageUp/Down, Alt+←→, ホイール/ドラッグ/矩形選択/歌詞 IME が従来どおり動作 |
| レイアウト回帰 | niri screenshot | 976×1040 で横クリップ/折返し/重なりなし。`design/app-shots2/app-{daw,score,retro}.png` を確認 |

## UI デザインシステム（Refined Console v2 / T32）の確認

| 手順 | コマンド | 確認内容 |
| :--- | :--- | :--- |
| トークン/コントラスト/プリミティブ単体 | `cargo test -p kss-ui` | glacial-ink Dark/Light＋warm-tape Retro の全 hex、主要コントラスト 4.5:1 以上、ボタン状態色、寸法定数 60/288/164/28 等、同梱フォント/OFL/SHA-256 |
| ワークスペース検証 | `cargo fmt --all -- --check` / `cargo clippy --workspace --all-targets -- -D warnings` / `cargo test --workspace` | 既存 T16〜T27 を含む全テスト・警告なし |
| スモーク | `KSS_AUDIO_OUTPUT=null cargo run -q -p kss-app -- --smoke --profile daw\|score\|retro` | プロファイル初期化・既存スモーク手順・フォント登録失敗時フォールバックの非破壊 |
| 実アプリ GUI（niri） | `KSS_AUDIO_OUTPUT=null ./target/debug/kernel-sound-studio --profile <p> &` → `niri msg action screenshot-window` | 60px 統合トランスポートの中央寄せと 34px Instrument Sans タイムコード、DAW ツールバー単一行（`ミックスWAV書出` 非折返し）、プロファイルタブ DAW / Score の 2 件、Center の「パターン / SFZ」タブと 16 ステップパッド、無彩色波形＋選択 accent、288px ミキサー/リージョン、C3/C4/C5 鍵盤ラベルと C4 押下、実効 80px 鍵盤、Score 3モード（入力/編集/パート）の単一コマンドバー＋文脈ドック、テーマ Dark/Light/Retro。スクリーンショットは `design/app-shots2/app-{daw,score,retro}.png`（ローカル gitignored、976×1040） |
| スクリーンショット目視 | `scripts/screenshot-wayland.sh`（ツールがある環境） | 全プロファイルでクリップ・重なりなし（無い環境は理由付き SKIP） |
| フォント資産 | `sha256sum assets/fonts/*.ttf assets/fonts/OFL-*.txt` | [design-system §2](design-system.md) の記録と一致 |
| 残課題確認 | [design-system §7](design-system.md) | フォーカスリング外側 offset は GPUI border 代替、hover/タブ補間は即時、ローディング進捗 UI は非同期待機未接続、B/C 案は未実装 |

## 配布・回帰検証・性能ベースラインの検証確定（T27）

自動確認は配布アーカイブの生成・内容・チェックサム、CI 全ジョブ、ヘッドレス Wayland スクリーンショット、性能ベースライン、全ワークスペーステストまでです。実機 GUI 操作・実オーディオ聴取・Windows 実機での実行ファイル起動は上記および下記の手動項目で確認します。

| 手順 | コマンド | 確認内容 |
| :--- | :--- | :--- |
| Release 成果物（`workflow_dispatch`） | `gh run view 51923253130 --json status,conclusion,jobs` / `gh run download ... --name kernel-sound-studio-linux`・`kernel-sound-studio-windows` | Linux tar.gz と Windows ZIP の両ジョブが成功し、成果物がアップロードされる（タグ時のみ Release 添付ジョブが走る） |
| 成果物の整合性 | `cd dist && sha256sum -c kernel-sound-studio-0.1.0-linux-x86_64.tar.gz.sha256 && sha256sum -c kernel-sound-studio-0.1.0-windows-x86_64.zip.sha256`、`tar -tzf ...`、`unzip -l ...` | 両チェックサムが `OK`。Linux は `kernel-sound-studio`／`kss-cli`／`kss-clap-worker`／`bin/sfizz_render`／`plugins/sfizz.clap`／`licenses/`、Windows は `kernel-sound-studio.exe`／`kss-cli.exe`／`licenses/` を含む |
| CI 全ジョブ | `gh run view 51927153814 --json status,conclusion,jobs`（および 51926054942） | Linux/Windows の fmt／clippy／test、Wayland feature check、ヘッドレス Wayland screenshot、perf baseline smoke の全ジョブが `success` |
| ヘッドレス Wayland スクリーンショット | CI `wayland-screenshot` 成果物（`dist/screenshot/kss-daw.png` 相当）を取得して `stat`／サイズ確認 | PNG が生成されアップロードされる（確認実行で 190603 bytes） |
| 性能ベースライン（退行チェック） | `KSS_AUDIO_OUTPUT=null scripts/perf-baseline.sh --runs 2 --mode check --baseline dist/perf/report.json --out "${TMPDIR:-/tmp}/t27-perf" --bin target/release/kernel-sound-studio` | daw／score／retro の elapsed・peak RSS がすべて `ok`（1.5 倍以内）で終了コード 0、`report.json`／`report.md` が生成される |
| 全ワークスペース | `cargo test --workspace` | 全 217 passed／0 failed／2 ignored（`#[ignore]` の実機依存テストを除く全テストが成功） |

## Windows 実機

- [ ] `cargo build --workspace` と GUI 起動、`--smoke` の各プロファイル
- [ ] 配布 ZIP（`scripts/package.sh windows` の成果物）が展開でき、実行ファイルが起動する
- [ ] 実オーディオ出力・MIDI 入力（`midir`）の接続確認
- [ ] ネイティブワーカー: `pwsh native/clap-worker/build-windows.ps1` と
      `pwsh native/vst3-worker/build-windows.ps1`（MSVC Developer PowerShell）で
      `kss-clap-worker.exe` / `kss-vst3-worker.exe` が生成され、`--help` が成功する
- [ ] Windows VST3 worker は**音声ワーカー専用**（`OPEN_EDITOR` は未対応エラー）。
      実 `sfizz.vst3` のロード／PROCESS 非無音／状態保存復元／クラッシュ隔離を確認する
      （エディタ GUI は未達として残課題）
- [ ] Windows ZIP に `kss-clap-worker.exe` / `kss-vst3-worker.exe`（存在時）と
      `licenses/VST3-SDK-MIT.txt` 等が含まれる
- [ ] `sfizz_render.exe` が同梱された場合の SFZ 再生（`sfizz.clap` の Windows 自動取得は上流が
      `.exe` インストーラのみのため未対応）
- [ ] 対象プラットフォームは Linux / Windows。**macOS は対象外**として検証・残課題に含めない

## 互換オラクル

- [ ] MuseScore 往復: MusicXML インポート → 表示・編集 → エクスポート → MuseScore で再インポートして記譜が保たれる
- [ ] Verovio オラクル（CI の Linux ジョブ。`KSS_VEROVIO_DIR` 設定時）: レイアウトが基準と比較できる。ダウンロード失敗時は理由付きスキップであること
- [ ] sfizz 実機オラクル: 固定サンプルでの `sfizz_render`／CLAP 経路の非無音レンダと状態保存→復元（自動テストは `KSS_SFIZZ_*` 環境変数がある環境でのみ実行）

## ヘッドレス Wayland スクリーンショット

- [ ] `scripts/screenshot-wayland.sh`（Xvfb＋weston x11-backend、撮影は X11 root ウィンドウを ImageMagick `import`）を実行し、PNG が `dist/screenshot/` に生成される。weston は wlr-screencopy 非対応のため grim では撮影できない。`weston` / `Xvfb` / 撮影ツール（`import` または `xwd`＋`convert`）が無い環境では SKIP 理由が表示され、成功と誤認しない
- [ ] ベースライン PNG との比較（ImageMagick `compare` がある場合のみ画素差。無い場合は寸法のみ）
- [ ] CI の `wayland-screenshot` ジョブ成果物（`continue-on-error` のため失敗時はログと `weston.log` / `app.log` を確認）

## 配布・クロスプラットフォーム検証（T43）

- [ ] Linux: `native/vst3-worker/build.sh` で `kss-vst3-worker` をビルドし、
      `scripts/package.sh linux --appimage`（`APPIMAGETOOL` 指定）が終了コード 0 で完了する
- [ ] Linux tar.gz を展開し、`kernel-sound-studio` / `kss-cli` / `kss-clap-worker` /
      `kss-vst3-worker` / `bin/sfizz_render` / `plugins/sfizz.clap` の存在を確認する
- [ ] `licenses/` に `VST3-SDK-MIT.txt`、`CLAP-MIT.txt`、`sfizz-BSD-2-Clause.txt`、
      `Bravura-OFL.txt`、UI フォント OFL 3 本（IBMPlex / InstrumentSans / JetBrainsMono）が
      含まれることを確認する
- [ ] 展開先で各バイナリの `ldd` に `not found` が無いこと、`kernel-sound-studio --version`、
      `kss-vst3-worker --help`、`KSS_AUDIO_OUTPUT=null kernel-sound-studio --smoke --profile retro`
      が成功することを確認する
- [ ] 展開先の `kss-vst3-worker` 単体で実 `sfizz.vst3` をロードして非無音 PROCESS が得られることを
      確認する（sfizz.vst3 は同梱されないため環境変数／パスで用意）
- [ ] AppImage: `--version` と環境変数外部パス無しの `--smoke --profile retro` が成功し、
      ログの `sfizz_render` / `sfizz.clap` が AppImage マウント先から解決されることを確認する。
      FUSE 不可環境では `APPIMAGE_EXTRACT_AND_RUN=1` で実行できる。AppStream 警告・
      1x1 プレースホルダーアイコンは既知の制約
- [ ] GitHub Actions の `ci.yml`（`windows-latest` の MSVC ワーカービルド＋`--help`）と
      `release.yml`（Linux VST3 worker ビルド／AppImage best-effort、Windows ワーカービルド）が
      push 後に成功することをログで確認する
- [ ] Windows 実機で `kss-vst3-worker.exe` の音声ワーカー動作（エディタ未対応）、ZIP 同梱物、
      ライセンス表示を確認する（上記 Windows 実機チェックリストと併せて実施）
- [ ] 対象は Linux / Windows。macOS は対象外として確認対象から外す
