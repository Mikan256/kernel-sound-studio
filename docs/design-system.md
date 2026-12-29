# デザインシステム — Refined Console v2（A Quiet Console / glacial-ink）

最終更新: T52（2026-12-27、T51 音MAD パネル反映）。T31 の仕様 `design/refined-spec.md` と凍結モックアップ
`design/kss-refined-mockup.v2-approved.html` を実装のリファレンスとする。`design/` は
ローカル・gitignored の成果物で、実装の正本は本ドキュメントと `crates/kss-ui` です。

## 1. コンセプト

> 「静かなスタジオの計器：アルミと磁器の面、墨の文字、氷青のシグナル1色。数字だけが大きく、クロームは囁く。」

- **Logic / Apple 的な簡潔さ:** 統合トランスポート、中央の大きなタイムコード、静かな罫線、
  面の一段差（`bg → surface → raised`）だけで構成する。カードの多重枠・グラデーション・
  グロー・左ボーダーカード・絵文字は使わない。
- **単一アクセント:** `accent` は再生、選択、フォーカス、再生線の信号にだけ使う。波形・
  トラック・ミキサーは無彩色で、選択リージョン / 選択トラックだけが accent を持つ。
- **系列色は予備:** `ThemeTokens::series[1..6]` は生成パレットとして保持するが、
  タイムライン・ミキサー・波形・鍵盤・Score のクロームでは使わない。トラックは番号・
  名前・波形形状・M/S 文言で識別する。
- **テーマ:** Dark（既定、既定のプロファイル表示） / Light / Retro（暖色ダーク）の 3 つ。
  キー名 `retro` は互換のため維持し、中身は `warm-tape` 生成ダークへ差し替えた。

## 2. フォント（同梱・SIL OFL 1.1）

| 役割 | ファミリ / ウェイト | ファイル | 出典 | SHA-256 |
| --- | --- | --- | --- | --- |
| UI・表示・タイムコード | **Instrument Sans**（可変 wdth/wght、400–600） | `assets/fonts/InstrumentSans[wdth,wght].ttf` | [google/fonts ofl/instrumentsans](https://github.com/google/fonts/tree/main/ofl/instrumentsans) | `b24f1812584816958afcf22e22d08e44318c5e51651e25d2438efdde389b33b1` |
| 和文 UI / フォールバック | **IBM Plex Sans JP** Regular 400 | `assets/fonts/IBMPlexSansJP-Regular.ttf` | [google/fonts ofl/ibmplexsansjp](https://github.com/google/fonts/tree/main/ofl/ibmplexsansjp)（既存同梱） | `372f8bba95f386856ae435dc0e69f08db1cac29bed513d99171a0ae2d307ba2a` |
| 和文 UI / フォールバック | **IBM Plex Sans JP** Medium 500 | `assets/fonts/IBMPlexSansJP-Medium.ttf` | 同上 | `1d09f5e25b19e54b2c55da70de58f9962512c3e07ed7c3e1c9bad77ace5c22e6` |
| 和文 UI / フォールバック | **IBM Plex Sans JP** SemiBold 600 | `assets/fonts/IBMPlexSansJP-SemiBold.ttf` | 同上 | `5985c29d2d5d444072915cf5874dc80e0a3f5fadbf14a9e3013a03a8fe6d7ff5` |
| データ・パス・サンプル数 | **JetBrains Mono**（可変 wght、400–600） | `assets/fonts/JetBrainsMono[wght].ttf` | [google/fonts ofl/jetbrainsmono](https://github.com/google/fonts/tree/main/ofl/jetbrainsmono)（既存同梱） | `48715a42ec242c21e9f02692891e147d022299a52e48d5e413e1a942193ffeda` |

**ライセンス本文（同梱、SHA-256）:**

| ファイル | SHA-256 |
| --- | --- |
| `assets/fonts/OFL-IBMPlex.txt` | `7e6b2818edbd8f6a01ae80641cc8f16a51080d08fb4e532be3a0b6f74adb07da` |
| `assets/fonts/OFL-InstrumentSans.txt` | `9e27a72ed30eb49a08678f6a5d6ed98ec7ba5368f541637ee0683ec9134ef966` |
| `assets/fonts/OFL-JetBrainsMono.txt` | `b2fe5e8987594e9ffd1d2ca52a2f5d73eb8335243893c5d6254b5ad69269591d` |
| `assets/fonts/OFL-FAQ.txt` | `2226f2d4aaa2fba54ebb26ff7f0256fb3d3b621e7714329a7de6f9429129a091` |

- **役割:** `kss_ui::fonts::ui_font()` は Instrument Sans、和文は `IBM Plex Sans JP` →
  `Noto Sans CJK JP` → `Noto Sans JP` へフォールバック。`display_font()` は Instrument Sans
  500（34px タイムコード等）。`mono_font()` は JetBrains Mono。`ui_font_weight(400/500/600)`
  を使い、700 は使わない。
- **登録:** `kss_ui::register_ui_fonts(cx)` が起動時に上記 5 ファイルを埋め込み登録する。
  既登録時はキャッシュし、失敗しても panic せずフォールバックで継続する。
- **廃止:** 旧コンデンス表示書体は v2 で製品表示から廃止（`FONT_DISPLAY` は Instrument Sans の
  互換エイリアス）。TTF と OFL 本文は削除済み。配布物の `licenses/` は
  `OFL-InstrumentSans.txt` をコピーする（`scripts/package.sh`）。
- **Bravura**（Score 記譜、OFL）は従来どおり `assets/fonts/` に同梱し、Score 初期化時に登録する。

## 3. トークン（`crates/kss-ui/src/tokens.rs`）

### 3.1 カラーパレット（`glacial-ink` / `warm-tape retro`）

生成元: `palette.py --hue 226 --mood calm --scheme mono --chroma 0.11 --name glacial-ink`、
Retro は `palette.py --hue 66 --mood warm --scheme mono --chroma 0.10 --name warm-tape` の
dark セット。`design/refined-palette.css` と同じ値で、コンポーネントは必ず `ThemeTokens`
参照を使い、hex リテラルを置かない。

| Token（`ThemeTokens`） | Dark（既定） | Light | Retro（warm-tape） |
| --- | --- | --- | --- |
| background / `--bg` | `#0d1011` | `#eff4f6` | `#120f0b` |
| surface / `--surface` | `#111415` | `#f5fafd` | `#17130f` |
| surface_alt / `--raised` | `#151819` | `#fcfefe` | `#1c1714` |
| border / `--line` | `#1e2325` | `#d2d9db` | `#28231e` |
| text / `--text` | `#d9dfe2` | `#1c2022` | `#e7e0d9` |
| text_muted / `--muted` | `#98a0a3` | `#636a6d` | `#a69d94` |
| accent / focus / playhead | `#5eb8db` | `#036785` | `#d69e64` |
| accent_soft / selection | `#0f2731` | `#d1edfa` | `#302111` |
| on_accent | `#000000` | `#ffffff` | `#000000` |
| danger | `#e88f85` | `#91423b` | `#e88f85` |
| warn | `#cca369` | `#7b5519` | `#cca369` |
| success / `--ok` | `#84ba8f` | `#376b44` | `#84ba8f` |
| info | `#6bbbb6` | `#0f6c67` | `#78b3d6` |
| key_white / key_black | `#e6eaec` / `#14191b` | `#fcfdfe` / `#1f2426` | `#e6dfd6` / `#221a12` |
| series-1..6（予備） | `#72c0e0` `#ca8495` `#95c38d` `#8f96d2` `#e1a67c` `#4eadab` | `#035e79` `#965566` `#376131` `#60669f` `#7a471e` `#087c7a` | `#dca976` `#4cacb4` `#dc9ec5` `#96a362` `#8eb7ed` `#cd8777` |

**コントラスト実測（WCAG、単体テストで固定）:**

| ペア | Dark | Light | Retro |
| --- | --- | --- | --- |
| text / bg | 14.19:1 | 14.81:1 | 14.62:1 |
| text / surface | 13.75:1 | 15.62:1 | 14.00:1 |
| muted / surface | 6.96:1 | 5.24:1 | 6.93:1 |
| accent / surface | 8.24:1 | 6.09:1 | 7.86:1 |
| on_accent / accent | 9.36:1 | 6.40:1 | 8.93:1 |
| danger / surface | 7.67:1 | 6.56:1 | 7.65:1 |

すべて 4.5:1 以上（`major_pairs_meet_contrast_4_5`）。状態色は必ずアイコン＋ラベルを併記し、
色だけで意味を伝えない。

### 3.2 タイポグラフィ・余白・角丸・寸法・モーション

- **Type scale（`scales.py --target app --base 14 --ratio 1.25 --density normal`）:**
  `font_size_2xs / font_size_sm = 11`, `font_size = 14`, `font_size_title = 17.5`,
  `font_size_l = 22`, `font_size_xl = 27.5`, `font_size_2xl = 34`。行送り 1.5 / 1.3 / 1.15、
  大表示は letter-spacing −0.02em、数値は tabular-nums。日本語ラベルは sentence-case。
- **Spacing:** `spacing_xs = 4`, `spacing_sm = 8`, `spacing_md = 12`, `spacing_lg = 16`,
  `space_6 = 24`, `space_7 = 32`, `space_8 = 48`, `space_9 = 64`（`space_2` は 8 の互換別名）。
- **Radius:** `radius = 4`（操作系・チップ・リージョン・入力）、`radius_panel = 8`
  （パネル・セグメント容器）、`radius_overlay = 14`（オーバーレイ / シート）、
  `radius_pill = 999`（再生丸ボタン・メーター・進捗）。
- **Elevation:** 罫線 1px `border`。影はオーバーレイのみ
  `elevation::OVERLAY_OFFSET_Y = 8`, `OVERLAY_BLUR = 24`, `OVERLAY_ALPHA = 0.28`
  （`0 8px 24px rgba(0,0,0,.28)`）。グロー・多重影・グラデーションは禁止。
- **Dimensions（`tokens::dimensions`）:** TOPBAR 60 / INSPECTOR 288 / CENTER_MIN 520 /
  BOTTOM_TRAY 164 / FOOTER 28 / PANEL_HEADER 44 / PANEL_HEADER_COMPACT 40 / TOOLBAR 40 /
  TIMELINE_TRACK_HEADER 172（compact 160） / TIMELINE_RULER 24 / BUTTON 32 /
  TOOLBAR_BUTTON 28 / ICON_BUTTON 32 / PLAY_BUTTON 40 / TOGGLE 24 / MS_TOGGLE 24×22 /
  FIELD 32 / SCORE_PART_RAIL 196 / NOTE_PALETTE 58 / BANNER 44 / KEY_WHITE 104 /
  KEY_BLACK 64 / FOCUS_RING 2px（offset 2px、横 fader 容器のみ 3px）。
  `KEY_WHITE_HEIGHT = 104` / `KEY_BLACK_HEIGHT = 64` は 164px トレイ＋40px 見出しの
  仕様寸法（モックアップ基準）。実アプリでは DockArea のタブバーとステータス行が
  同じ 164px 内に収まるため、画面鍵盤は実効高
  `BOTTOM_TRAY_HEIGHT − PANEL_HEADER_COMPACT_HEIGHT − TOOLBAR_BUTTON_HEIGHT − 16 = 80px`
  （最小 64px）に適応し、押下状態行とフッターのクリップを防ぐ。
- **Icon:** 24 グリッド、表示 16 / 20 / 24px、1.5px ストローク、round cap/join、
  `currentColor`。絵文字は使わない。
- **Motion（`MotionTokens::DEFAULT`）:** 120ms micro / 200ms small / 300ms large / 450ms xl。
  ease-out `cubic-bezier(.2,.8,.2,1)`、ease-in `cubic-bezier(.4,0,1,1)`、
  ease-inout `cubic-bezier(.65,0,.35,1)`。再生位置は 50ms ポンプ（線形）、
  `prefers-reduced-motion` では opacity のみ／即時切替。
- **Focus:** `focus` = `accent`、2px リング。`focus_visible()` でキーボード操作時のみ表示し、
  offset 2px トークンは予約（GPUI の border ベースリングは外側オフセットを持たないため、
  現行描画は 2px accent 枠で代替 — 残課題参照）。

## 4. プリミティブ（`crates/kss-ui/src/primitives.rs`）

- **Button:** default = `surface_alt`＋`border`＋`text`。hover = `surface`＋`text_muted` 枠。
  active / selected = `accent_soft`＋`accent` 枠＋`accent` 文字、primary は `accent` 面＋
  `on_accent`。compact toolbar ボタンは非選択時 transparent＋muted 文字で、hover で面が出る
  静かなクローム。disabled は破線枠＋破線背景なし＋muted 文字（opacity で薄めない）。
- **Icon button:** 非選択は transparent＋muted、hover で `surface_alt`、selected は
  `accent_soft` / `accent`、disabled は破線。play は 40px 丸（`radius_pill`）で、
  再生中は `accent` 面＋`on_accent`。
- **Tab / Panel header:** tab は 44px、11px・500、選択時 600＋下 2px `accent`。
  パネル見出しは 44px（compact 40px）、`surface` 背景＋下 1px 罫線。
- **Banner / Error card:** バナーは 44px・danger/surface 10% 混合面＋45% 混合枠＋
  16px アイコン＋「エラー」ラベル（色だけに依存しない）。エラーカードは 8×10 パディング、
  radius 8、danger 8% 混合面＋45% 混合枠。復旧アクション（別名で保存 / 再試行 / SFZを開く /
  復旧 / 状態保存 / 閉じる）を必ず置く。
- **Empty state:** 罫線カードを重ねず、面の中央にアイコン（呼び出し側）・17.5px 見出し・
  14px 説明・任意 CTA を置く。破線の空枠は使わない。
- **Progress:** `progress_bar(fraction, &tokens)` は高さ 4px、track = `border`、
  fill = `accent`、radius pill。ローディング/スキャンの 3/5 は `aria-valuenow=3` と文言で示す。
- **Fader / Keyboard:** fader は 4px レール＋accent の塗り、フォーカスリング 2px。
  鍵盤は `key_white` / `key_black` のテーマ色に従い、白鍵ラベルは `key_black`（高コントラスト）、
  押下は `accent` 面＋`on_accent`。押下 C4 はウェイト 600。
- **コンポーネントテーマ:** `kss-app::ui::apply_component_theme` が `Theme` の
  background / surface / border / text / muted / accent / accent_soft / focus / tab_active /
  radius / radius_lg / font_family を `ThemeTokens` から同期する。コンポーネント内に
  hex リテラルを置かない。

## 5. A Quiet Console の実装（`crates/kss-app/src/ui.rs`）

- **シェル（T37 統合）:** プロファイル segmented は **DAW / Score の 2 つ**。Retro は
  DAW ワークスペースへ統合済みで、`--profile retro` は `ProfileId::Retro` を `Daw` に
  正規化する後方互換エイリアス（スモークは `profile=daw requested=retro effective=daw`）。
  トップバー 60px（ブランド＋プロファイル segmented、中央に undo/redo／
  play 40px／stop／34px Instrument Sans のタイムコード＋11px samples、右に「再生中」チップ・
  「保存済み / 未保存の変更あり」ピル・テーマ切替・終了 quiet ボタン）。フッター 28px
  （プロジェクト名・BPM・拍子・サンプルレート／ショートカット・プロファイル）。
  DockArea は Center / Inspector 288px / Bottom 164px を維持し、T37 で DAW の Center に
  「パターン / SFZ」、Bottom に統合鍵盤を追加（鍵盤は `daw-keyboard` に一本化）。
  `retro.*` コマンドは `daw.*` の互換エイリアスとして同一状態へルーティングする。
- **DAW タイムライン:** 単一行の compact ツールバー（WAV追加・トラック追加/削除・
  リージョン分割/末尾トリム/削除・←→移動・ミックスWAV書出をセパレータでグルーピング）。
  波形は無彩色（`text_muted`）、選択リージョンのみ 2px accent 枠＋accent_soft 混合面＋
  accent 波形＋再生線 2px accent＋上端 8px 三角。トラック列は 172px、番号チップは
  無彩色（選択時 accent、`on_accent`）、M/S は 24×22 のトグル。重複ステータス行・
  デフォルトのヒント文は通常時に出さない（エラー/メッセージ時のみ 1 行）。
- **Inspector（ミキサー）:** マスターバス（22px Instruments Sans dB、16 セルメーター、
  横 fader バー、−1/+1/0dB、再生状態テキスト）、トラック 4 行（34px、選択は accent_soft、
  番号チップは選択時 accent、gain/pan、M/S フラグ）、トラック追加/削除/ミュート/ソロ、
  音量/パン 5 ボタン、名前入力＋名前適用、ミックスWAV書出を独立右寄せ行に配置。
  4 行以上/長い名前でも折返しを起こさない。
- **Inspector（リージョン）:** 選択リージョンのファイル名・オフセット・長さ・フェード・
  開始位置を 21px 行で整理。トリム/フェードは compact quiet ボタン。空状態は説明のみ。
  エラーは 44px バナー＋エラーカードで表示。
- **画面鍵盤:** 15 白＋10 黒の連続配置（`layout_keyboard`）、ラベルは C3 / C4 / C5 のみ、
  押下 C4 は accent、MIDI 48–72。実効キー高は 80px（上記寸法式）に適応し、見出し/
  ステータス行を 28px コンパクトボタン＋py 2px で整列してクリップを防ぐ。
- **パターン / SFZ（T37 で DAW に統合）:** 旧 Retro プロファイルの専用パネルは廃止し、
  統合 DAW の Center タブ **「パターン / SFZ」**（`daw-pattern`、内部実装は `RetroViewPanel`）として
  利用する。左の SFZ バー（36px、ラベルは muted「SFZ 音源」）、compact ツールバー、
  ビット低減状態行、16 ステップパッド＋状態行を `surface` セクションにまとめ、
  選択ステップ・ON/OFF・音名・ベロシティを表示。パッドのマイクロテキストは opacity を
  使わず fg を明示（低コントラスト改善）、パターン/ピアノロールはテーマトークンに追従。
  既定ビット低減は統合状態で **8 bit / 24 kHz ON**。SFZ 設定、パターン試聴、パターン
  Undo/Redo、16 ステップの `retro.pattern_*` と `daw.pattern_*` は同じ `DawState` を操作する。
  Retro のテーマ/パレット（キー名 `retro`）だけはテーマとして残る。
- **音MAD（T51 / `daw-mad`）:** DAW の Center タブ **「音MAD」**（`daw-mad`、タブ順 4、`PanelKind::Mad`）を
  `crates/kss-app/src/mad_ui.rs` の `MadPanel`（`mad-panel`）で追加した。DAW プロファイルだけに表示し、
  Score には出さない。音声のみの Audio-only UI で、動画・映像・プレビュー画面は持たない。
  - **クロームとツールバー:** すべて `ThemeTokens` 参照（hex リテラルなし）。`mad-toolbar` は `surface` 面＋
    下 1px `border`、`compact_tool_button` / `compact_icon_tool_button` で「音声を読込」「自動スライス」
    （`mad-import-audio` / `mad-auto-slice`）、Undo/Redo アイコン（`mad-undo` / `mad-redo`、不可時は
    半透明、`focus` は 2px accent）、試聴/停止（`mad-preview` / `mad-stop`）、「WAV 書出」
    （`mad-export-wav`）＋ループ入力（`mad-export-loops`、44px 幅）、BPM 入力（`mad-bpm-input`、64px 幅）、
    ffmpeg 状態（`mad-ffmpeg-status`：6px ステータスドット＋ `mono` 11px muted のパスまたは案内文、
    最大幅 360px で ellipsis）を 1 行に折返し可で並べる。右上に accent 系 `badge("ON n/16")`。
  - **素材・波形・インスペクタ:** 未読込は `empty_state`（「音声素材がありません」＋読込案内）。
    波形は `canvas` で `surface_alt` 面・中央 1px `border` ベースライン・無彩色ピーク・選択範囲は
    `selection` 混合面＋選択スパンは `text`、非選択スパンは `text_muted` 混合、選択範囲境界とフェード位置は
    `accent` の縦線（高さ 126px・192 列）。スライス一覧（`mad-slice-list`、最大高 188px 内部スクロール）は
    選択行が `accent_soft` 面＋`accent` 1px 枠＋2px focus 枠、ID チップは選択時 accent/`on_accent`、
    行は名前・`start..end`・パラメータ要約（`P+2 · S1.50x · Rev · -3.0dB · F10/20 · Norm` 等）・尺（秒）を
    `ui_font` / `mono` で表示。インスペクタ（`mad-inspector`、288px 幅・`surface_alt`・`radius_panel` 8px）は
    スライス ID `badge`、名前、SR、範囲要約、数値入力（範囲・ピッチ・ストレッチ・ゲイン・フェード）と
    ± ボタン、`reverse`/`normalize`（`mad-slice-reverse` / `mad-slice-normalize`、選択状態は accent、
    状態チップ `REV`/`—`）、「途中で分割」（`mad-slice-split`）と「削除」（`mad-slice-delete`）を縦に
    コンパクト配置する。入力確定は Enter/Blur、フォーカスは `focus` 2px。
  - **8 パッド:** `mad-pads` は見出し「8 パッド」＋ muted のヒント（「クリックで試聴 · Shift+クリックで
    選択スライスを割当」）、2 行 × 4 列・高さ 46px の `mad-pad-0`..`mad-pad-7`。割当済みは accent 12% 混合面＋
    accent 55% 混合枠＋番号 22px チップ（accent 面＋`on_accent`）＋名前 `ui_font_weight(500)`、空は
    `surface_alt`＋`border`＋muted「空」。hover は accent_soft/surface 混合、選択時 focus 2px。
  - **16 ステップパターン:** `mad-pattern` 見出しに `badge("n/16 ON")`・`badge("BPM ...")`・
    「パターンクリア」（`mad-pattern-clear`）を並べ、`mad-step-0`..`mad-step-15` を 8 列 × 2 行・セル高 58px で
    配置。ON セルは `accent` 面＋`on_accent` 文字、選択セルは `accent_soft` 面＋`accent` 2px 枠、OFF 非選択は
    `surface_alt`＋`border`。セル内は 10px `mono` 番号、`ui_font_weight(600)` スライス名（空は「−」）、
    10px `mono` のピッチ/ベロシティまたは「OFF」。`mad-step-editor` は選択ステップ番号・ON/スライス・BPM の
    `badge`、状態ヒント、「ステップクリア」、スライスチップ一覧（`mad-step-slice-list`、最大高 64px スクロール、
    選択チップは accent）＋「クリア」、ピッチ／ベロシティ入力（`mad-step-pitch` / `mad-step-velocity`）と
    ± ボタンを持つ。下部に muted の操作ヒント（WAV 内蔵デコーダ・Undo/Redo 説明）を置く。
  - **状態・フィードバック:** `error_card("音MAD", ...)` とメッセージ行は `motion_duration()` で
    `tokens.motion.duration_small`（reduced-motion では 0ms）のフェード表示。`MadPanel` は `ThemeTokens::for_theme`
    で全テーマ（Dark / Light / Retro）に追従し、トークン外の色・絵文字・グラデーションを持たない。
  - **検証:** `mad_ui.rs` の純粋ロジック単体テスト（入力パーサ、波形ヒット、分割点、要約、モーション、
    結果振り分け）と `kss-app/tests/mad_shell.rs`。画面操作と聴感は手動チェックリストで確認する。
- **Retro 互換レイヤー:** `kss-container-retro` は `RetroState = DawState`、
  `RetroContainer = DawContainer`、pattern 型の再エクスポートのみ。別状態・別コンテナ・
  重複鍵盤パネル（`retro-keyboard`）を持たず、`RETRO_EDITOR` / `RETRO_EDITOR_MANIFEST` /
  `RETRO_PROFILE` は DAW 側のエイリアス。テスト用 pattern 実装は
  `kss-container-daw::pattern` に移設した。
- **VST3 プラグインラック（T38 / T41）:** DAW Inspector の「プラグイン」タブ（`daw-plugin-rack`）に
  VST3 パス入力＋「参照...」（OS ダイアログ、`.so` は祖先 `.vst3` バンドルへ正規化）＋
  raised **「VST3を読込」**、参照 CLAP 挿入（`daw-insert-plugin`）を配置。`KSS_VST3_PLUGIN` で
  入力欄を初期化し、`KSS_VST3_AUTOLOAD=1` は検証・撮影時のみ起動直後にロード（ Inspector 先頭を
  プラグインタブへ）。プラグインカードは VST3/CLAP バッジ、名前、ID/パス、レイテンシ、保存状態
  bytes、エディタ状態（閉 / 表示中 window 0x...）と **「エディタを開く／閉じる」**（X11/XWayland、
  `DISPLAY` 未設定は error_card）を表示。
  - **パラメータ:** ロード後に `list_parameters` / `parameter_string` を遅延キャッシュし、
    検索フィルタ・最大 48 件表示・208px 内部スクロール。各行は ID/タイトル・現在値（3 桁）・
    表示文字列・フラグ（PGM/BYP/LIST/RO/AUTO）。選択行の −/＋（ステップ or 0.02）＋数値入力
    （0.0〜1.0）＋適用で `set_parameter` を呼ぶ。program change/bypass は「特殊」ボタンへ分離。
    手動 key/value フォールバック（`daw-apply-param`）も保持。
  - **プログラム／ユニット:** `list_programs` のリスト前/次、リスト数/総プログラム数、番号入力＋
    読込（`select_program`）。program list data 非対応プラグインは明示。
  - **ユーザープリセット:** `KSS_PRESET_DIR` または XDG data 配下の `presets.json` へ現在の
    state bytes を Base64 で保存し、一覧から読込/削除。保存/読込/削除/破損エラーを error_card で表示。
  - **微polish:** パス欄/検索欄/手動欄のプレースホルダ短縮、保存状態/レイテンシの単語途中改行を
    解消（別行・スペース区切り）、カード余白拡大、Inspector 全体を縦スクロール可能にし、長いパス/
    名前は ellipsis＋スクロールで処理。Wayland ネイティブ GUI は非対応（X11/XWayland 固定）。
- **Score（T34 モード化）:** 上部は **48px 単一コマンドバー**。左に「新規 4/8/16 小節」の
  segmented グループ＋undo/redo アイコン、中央に**入力 / 編集 / パート**のモード segmented
  （既定 = **入力**、選択状態は accent_soft＋accent 枠）、右に「ファイル ▾」ポップオーバー
  （MusicXML 開く/保存・プロジェクト開く/保存を 4 ボタンに集約）と表示グループ
  （前ページ / 次ページ / 追従 / − / ＋ zoom）。全ボタンを常時 6 行並べる旧レイアウトは廃止。
  モードは `ScoreViewPanel::mode: Rc<Cell<ScoreUiMode>>` に保持し、再描画・タブ切替後も安定。
  - **入力モード:** 楽譜キャンバス直下に 2 行のコンパクトドック（raised 面＋line 枠＋radius 8）。
    1 行目: 音符入力 ON/OFF、音価 全/2分/4分/8分/16分、付点、休符、音符追加/休符追加。
    2 行目: 音名 C D E F G A B F♯、タイ、スラー、歌詞入力、右端に現在の入力状態
    `入力 ON/OFF · 音価 · 付点 · 音符/休符`。選択中の音価・付点・休符・入力トグルは accent で表示。
    既存 ID（`score-note-input-mode`, `dur-*`, `score-toggle-dot`, `rest-toggle`,
    `pitch-*`, `score-toggle-tie`, `score-toggle-slur`, `lyric-begin`, `score-add-note`,
    `score-add-rest`）とショートカットを維持。
  - **編集モード:** キャンバス下部の文脈バーに選択状態チップ（`N音選択` / `選択なし`）と
    操作ヒント、コピー・貼付け・削除・←→移動・音高↑↓・タイ・スラー・選択←→・小節追加/削除を
    1 行に配置。選択 0 件では選択必須ボタンを disabled（破線＋muted＋no pointer）、
    クリップボードなしでは貼付けを disabled、空選択時は「音符をクリック / ドラッグで選択
    （Shift+クリックで追加）」を表示。undo/redo は上部コマンドバーに残す。
  - **パートモード:** 左 196px パートレールに、スクロール可能なパート一覧
    （`score-part-list`、選択行は accent_soft＋accent 枠）、パート追加/削除、上へ/下へ/次パート、
    上段/下段スタッフ segmented、小節追加/削除、パート名・略称入力と明確な raised **「適用」**
    ボタン（`score-apply-part-name`）、歌詞入力を整理。入力/編集モードではレールを隠し、
    譜面キャンバスを全幅に広げる。
  - **空譜面ヒント:** 音符 0 件かつエラーなしのとき、キャンバス直上に非侵襲カード
    「最初の音符を置いてみましょう」＋キーヒント（`n` / `a–g` / `r` / `1–6` / クリック）＋
    「音符を追加」「MusicXMLを開く」ボタンを表示。キャンバスのクリック/ドラッグ/ショートカットを
    覆わない。音符が入るかエラー時は非表示。
  - **状態表示:** ステータス行は 11px muted の 1 行に集約（音符 / 小節 / 選択 / ページ / zoom /
    コピー、歌詞 IME、メッセージ）。警告・エラーは従来どおり 44px バナー＋エラーカード。
  - **互換性:** キャンバス/紙面/選択/再生カーソルは `ThemeTokens` 追従
    （`kss-container-score/src/canvas.rs`）。既存の全 ID・コマンド・ショートカット
    （`n`, a–g, r, 1–6, `.`, t, s, arrows, Delete, Ctrl+C/V, PageUp/Down, Alt+←→,
    ホイール/ドラッグ選択/矩形選択/歌詞 IME 等）は不変。
- **音声編集 / PluginRack:** パネル面を `surface` に統一し、ツールバーボタンを compact quiet
  へ統一。PluginRack のデバッグ行は mono 11 muted に整理し、空のデフォルトヒントを非表示。
- **テーマ切替:** トップバーの月アイコンで dark → light → retro を循環。既存の
  `ThemeRef` キー・プロファイル遅延初期化・起動テーマ適用を維持。

## 6. 検証とスクリーンショット

- 必須検証（T32/T34/T37）: `cargo fmt --all -- --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`、
  `--smoke --profile daw|score|retro`（指定の環境変数）、Markdown 内部リンク、`sha256sum` 照合。
  結果は最終報告で確認する。T37 追加テスト: `project_file` の統合往復・旧 Retro 移行・
  両ドキュメントマージ、`host_integration` のプロファイル/パネル/コマンド、Retro alias 単体。
- スクリーンショット: 旧 `design/app-shots/` は v1 の記録。v2 の実アプリ撮影は
  `design/app-shots2/app-{daw,score,retro}.png` に保存済み（niri で最新ビルドを撮影、976×1040）。
  T37 では `app-daw.png` に DAW の「パターン / SFZ」タブと DAW/Score の 2 プロファイル、
  鍵盤一本化を写し、`--profile retro` で撮影する `app-retro.png` も同じ統合 DAW
  ワークスペース（プロファイル表示は DAW）になることを確認しました。T38 では
  `KSS_VST3_AUTOLOAD=1`＋`KSS_VST3_PLUGIN` で実 `sfizz.vst3` をロードした
  `design/app-shots2/app-daw-vst3.png` を再取得し、参照ボタン・検索フィルタ・パラメータ一覧・
  VST3 カードが 976×1040 で崩れないことを確認します（T41 実測）。
  既存の `app-daw.png` / `app-score.png` / `app-retro.png` も回帰撮影します。
  DAW ツールバーはラベル短縮（`トラック+` / `トラック−` / `分割` / `削除`）とコンパクト余白で
  全ボタンが 1 行に収まり、`ミックスWAV書出` の折返しを解消した。トップバーは左グループ・
  中央 transport・右グループの 3 分割で、左右を等しい `flex_1`、中央を `flex_none` にして
  中央 transport グループを確実に中央寄せしている（左グループは 1120px 未満で wordmark を省略）。
  視覚レビューは T33。
- モックアップ（ローカル）: `design/kss-refined-mockup.v2-approved.html`,
  `design/refined-spec.md`, `design/refined-palette.css`, `design/refined-scales.css`,
  `design/refined-shots/`。

## 7. T42 実装済みと残課題（GPUI 制約を含む）

### 7.1 T42 で実装済み
- **Score ファイル▾メニュー:** `on_mouse_down_out` でメニュー外クリック、`Esc` キーで自動クローズ（`score_menu_should_close` を単体テスト）。ファイルボタンのトグルは描画時状態基準にして外側クリックとの競合を回避。Macro の開く/保存アイテム ID とショートカットは不変。
- **Score パート一覧キーボード:** Part モードで plain ↑/↓ により `ScoreState::select_adjacent_part` が前後パートを選択（端でクランプ、Alt/Ctrl/Shift 付きは既存操作へ）。`ScrollHandle::scroll_to_item` で一覧を追従し、パート名/略称入力欄も同期。`select_adjacent_part` の単体テストを追加。
- **モーション / フォーカス:**
  - `with_animation` を実際に適用: バナー 200ms、`progress_bar` フィル 200ms、Score ファイルストリップ 120ms、Score 入力/編集ドック切替 200ms、VST3 Inspector コンテンツ 300ms（ease-out 近似）。GPUI の `AnimationElement` は `App` の reduced-motion 設定に従う。
  - フォーカスリングは 2px accent border＋外側 2px spread / 2px blur の `BoxShadow`（主要 primitives の button/icon/tab/fader/keyboard）。
- **progress / busy:** `progress_bar` を VST3 パス選択ダイアログの待機状態（`open_vst3_click!` が busy を立てる）へ接続し、「VST3 を選択中 / ファイル処理を待機しています…」＋4px accent 進捗バーを表示。`busy_progress_fraction` をテスト。
- **DAW / Score 見た目:** DAW 波形を縦中央の対称振幅へ変更（DC オフセット/上寄りを回避、T17/T30 の意図維持）。DAW Piano Roll パネルはノート 0 件時に空グリッドではなく `empty_state` を表示し、通常タイムラインでも空トラックレーン（Piano Roll 等）に空状態メッセージを重ねて表示する。Score 再生カーソルは tick 0 でクレフ/調号/拍子記号グリフの実測右端（`x + advance_px`）＋`staff_space`（8px）より後ろから開始し、同小節頭に音符がある場合はその音符位置（属性右端より右）を優先するようレイアウト座標を補正し、実測座標を検証する E2E テストを追加（空小節: attr_end=91.76, cursor.x=99.76, staff_space=8.00 / 音符あり: cursor.x=107.04, note.x=109.04）。Score 入力ドックは 1 行目（音価/付点/休符）と 2 行目（音名 C〜B/F♯、タイ、スラー、歌詞入力）の両方を raised `tool_button` 面＋hover/press 状態に変更（選択中 accent 表示は維持、ID・動作・ショートカット不変）。
- **VST3 Inspector 微polish:** パラメータ名はハード切り詰めをやめ、`.truncate()`（GPUI の ellipsis）で表示幅に応じて省略（`parameter_title_for_display` テスト）。パラメータ見出し・検索・件数を独立カードとして上部に置き、プログラム/プリセットカードをその直後・パラメータ一覧より前に配置（`PLUGIN_SECTION_ORDER` テスト）。プログラム見出しは「プログラム」へ短縮して nowrap/truncate、一覧・プログラム名・プリセット名は ellipsis。カード padding を 10px、ヘッダ右 padding を追加、プラグイン名/プリセット名/プログラム名/表示文字列を truncate。Inspector・パラメータ一覧・プリセット一覧のスクロールバー幅を 8px にし、Inspector 全体を縦スクロール可能に維持。パラメータ内部スクロール（208px、最大 48 件）は維持。
- **関連テスト:** `ui.rs` の `t42_tests`（メニュー/Esc・busy/progress・セクション順・パラメータ名非ハード切り詰め）、`score_profile.rs`（パート ↑/↓/クランプ）、`primitives.rs`（120/200/300ms モーショントークンと progress 構築）、既存 `preset`・`vst3_ui`・`vst3_integration` テスト。

### 7.2 残課題（GPUI 制約・未検証）
- **hover/press の CSS 的トランジション:** GPUI の `.hover()`/`.active()` は状態スタイルを即時切替する API で、疑似状態間の 120ms 補間を直接持たない。ボタン/タブの hover/press は即時スタイル、画面遷移・ドック/メニュー/バナー/進捗/コンテンツ読込は `with_animation` で補間する方針（適用範囲を上記に明記）。タブ下線の補間も未適用。
- **非同期処理:** VST3 パス選択ダイアログ待機は busy/progress に接続したが、`daw.insert_vst3_plugin`・`list_parameters`（2625 件）・状態保存/復元は同期 RPC のため、処理中フレームを出すには将来バックグラウンドスレッド/バッチ RPC 化が必要。現状同期処理は壊さず維持。
- **フォーカスリング:** 外側 offset は GPUI に `outline-offset` がないため border 2px＋BoxShadow 2px spread で近似（レイアウトは動かさない）。
- **Wayland ネイティブ VST3 GUI:** X11/XWayland 固定（`DISPLAY` 必須）。GPUI への GUI 埋め込み・Windows/macOS ワーカー・他社 VST3 検証は継続課題。
- **その他:** Score パート一覧の PageUp/PageDown やドラッグスクロール追従は未拡張。VST3 パラメータ名は ellipsis 表示だが tooltip 全文表示は未実装。T39/T40/T41 の既存残課題は維持。

### 7.3 T51 音MAD パネル（実装済みと残課題）

- **実装済み:** `daw-mad` Center タブ（`PanelKind::Mad` / `MadPanel`）、`mad-toolbar`（読込・自動スライス・Undo/Redo・試聴／停止・WAV 書出・ループ入力・BPM 入力・ffmpeg 状態・ON バッジ）、波形／スライス一覧／インスペクタ（範囲・ピッチ・ストレッチ・ゲイン・フェード入力＋±、リバース・正規化、途中で分割・削除）、8 パッド、16 ステップグリッドとステップ編集エディタ、`error_card`／メッセージ表示、reduced-motion 尊重のフェード、全テーマの `ThemeTokens` 追従を実装した。Audio-only で動画・映像 UI は持たない。
- **残課題:** デコード・自動スライス・DSP・合成・書出・ffmpeg は同期実行で、背景ジョブ・進行中表示・キャンセル・世代ガードが無い。波形フェードハンドルのドラッグ編集、自動スライス検出範囲の適用前プレビュー、パッド解除ボタン、名前編集入力、パッド→ステップ割当 UI、パターン専用試聴ボタン（`mad_preview` は選択スライスを優先）、スライダードラッグ入力は未接続。`selected_slice` は保存しない。
- **確認:** 自動は `kss-app` の `mad_ui` 単体テスト・`mad_shell` 統合テスト・DAW スモーク、手動は [manual-checklist](manual-checklist.md) の音MAD 節（ffmpeg 不在時のエラー含む）。
