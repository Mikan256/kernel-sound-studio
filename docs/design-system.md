# デザインシステム（A Console / oxide-amber）

[README](../README.md) / [アーキテクチャ](architecture.md) / [配布](distribution.md) / [手動検証チェックリスト](manual-checklist.md)

T29 で Kernel Sound Studio の UI を **A Console**（酸化アンバー系の計器パレット、IBM Plex Sans JP / Barlow Condensed / JetBrains Mono、1px ヘアライン＋フォーカスリング）へ刷新しました。既存の Center / Inspector（296px）/ Bottom（168px）の Dock 構成とマニュアル・キーバインド・プロファイル所有権は維持しています。

## 1. トークン（`crates/kss-ui/src/tokens.rs`）

`ThemeTokens` は既存フィールド名を保ちつつ、以下のトークンを追加しました。`ThemeRef` のキーは `dark` / `light` / `retro` のままです。

### 1.1 パレット

| Token | Dark（既定） | Light | Retro |
| :--- | :--- | :--- | :--- |
| `--bg` / `background` | `#120f0b` | `#f7f3ec` | `#14100a` |
| `--surface` / `surface` | `#16130f` | `#fdf9f2` | `#1c1710` |
| `--raised` / `surface_alt` | `#1b1813` | `#fffdfa` | `#241d14` |
| `--line` / `border` | `#27231e` | `#dcd7ce` | `#4a3a22` |
| `--text` / `text` | `#e6e0d9` | `#27231e` | `#f2ddb8` |
| `--muted` / `text_muted` | `#a49d94` | `#6e685f` | `#bda77f` |
| `--accent` / `accent` | `#d1a255` | `#7c5500` | `#f0b45c` |
| `--accent-soft` / `accent_soft`, `selection` | `#2e220d` | `#f6e5cc` | `#3a2a12` |
| `--on-accent` / `on_accent` | `#000000` | `#ffffff` | `#1a1208` |
| `--danger` / `danger` | `#ed8c81` | `#963d36` | `#f2988b` |
| `--warn` / `warn` | `#d0a261` | `#7e5406` | `#e6c07c` |
| `--ok` / `success` | `#7fbc8c` | `#316c40` | `#9dc792` |
| `--info` / `info` | `#71b4db` | `#1f6588` | `#8fb8cf` |
| `--focus` / `focus`（= accent） | `#d1a255` | `#7c5500` | `#f0b45c` |
| `--playhead` / `playhead`（= text） | `#e6e0d9` | `#27231e` | `#f2ddb8` |
| series 1–6 | `#d7ac69` `#44abc2` `#e69aba` `#86a866` `#99b2f4` `#ce8767` | `#714e02` `#04798e` `#7e3c5a` `#587736` `#3e528c` `#9a5838` | `#eab765` `#7fbfd0` `#e2a0b8` `#a7bd7b` `#a9b6ec` `#d39a7d` |
| `--key-white` / `key_white` | `#e8dccb` | `#fffaf0` | `#f3dfb5` |
| `--key-black` / `key_black` | `#1c1711` | `#2a2219` | `#1c160d` |

コントラスト比（WCAG 2.x）は `ThemeTokens` の単体テストで主要ペア（text/bg・muted/surface・accent/surface・on-accent/accent・danger/surface・ok/surface・info/surface）が全テーマ 4.5:1 以上であることと、Dark 14.59 / 6.90 / 7.94 / 9.01、Light 14.11 / 5.25 / 6.34 / 6.65、Retro 13.41 / 7.63 / 9.66 / 10.04 の実測値近似を確認しています。色だけに意味を運ばないため、トラックは番号チップ＋名称、パッドは位置＋音名＋ON/OFF 文言、エラーはアイコン＋「エラー」ラベルを併記します。

### 1.2 型・余白・角丸・寸法・モーション

- 書体定数: `FONT_UI = "IBM Plex Sans JP"`, `FONT_DISPLAY = "Barlow Condensed"`, `FONT_MONO = "JetBrains Mono"`。フォールバックは Noto Sans CJK JP / Noto Sans JP / Noto Sans Mono CJK JP / `.SystemUIFont`。
- フォントサイズ: 11 / 11 / 13 / 15.5 / 18.5 / 22.5 / 27 px（`font_size_sm` / `font_size_2xs` / `font_size` / `font_size_title` / `font_size_l` / `font_size_xl` / `font_size_2xl`）。
- 余白: `spacing_xs=4`, `space_2=6`, `spacing_sm=8`, `spacing_md=12`, `spacing_lg=18`, `space_6=24`, `space_7=36`, `space_8=48`。
- 角丸: `radius=4`, `radius_panel=8`, `radius_overlay=13`。
- 主要寸法定数（`kss_ui::dimensions`）: トップバー 44、インスペクタ 296、中央最小 520、下部トレイ 168、フッター 24、パネル見出し 34、ツールバー 36、タイムライン左列 168、ルーラー 24、通常ボタン 30、ツールバーボタン 26、トグル 24、Score パートレール 196、音符パレット 58、バナー 40、鍵盤白 104 / 黒 64。
- モーション（`MotionTokens`）: 120 / 200 / 300 / 450 ms、ease-out `cubic-bezier(.2,.8,.2,1)`、ease-in `cubic-bezier(.4,0,1,1)`、ease-in-out `cubic-bezier(.65,0,.35,1)`。バナー入場は GPUI の `AnimationExt::with_animation` で 200ms ease-out（opacity + 上方向 8px）を実装し、`App::reduce_motion` を自動で尊重します。

## 2. プリミティブ（`crates/kss-ui/src/primitives.rs`）

- `tool_button` / `compact_tool_button` / `primary_tool_button` / `disabled_tool_button` / `tab` / `text_label` / `badge` / `panel_header` / `panel_surface` / `separator` / `toolbar_row`。
- `tool_button`: 既定 `raised` + `line`、hover `surface` + `muted`、押下 `accent_soft` + `accent`、selected `accent_soft` + `accent` 枠 + `accent` 文字、`primary_tool_button` は選択時 `accent` 面 + `on-accent`、disabled は破線 + `muted` + no pointer、focus-visible は 2px `accent`。
- `banner`（danger / warn / info、10% 混合面 + 枠 + アイコン + ラベル、入場 200ms）、`empty_state` / `empty_state_with_actions`、`error_card`、`fader`、`keyboard_key` / `keyboard`、`mix_color`。

## 3. UI 適用範囲（`crates/kss-app/src/ui.rs`、`crates/kss-container-score/src/canvas.rs`）

- トップバー 44px: ブランドマーク 24×24、プロファイル segmented、再生（アクティブ時 accent 面）/停止/undo/redo、Barlow Condensed 27px タイムコード + mono サンプル数、状態バッジ、テーマ切替（dark→light→retro）、終了。gpui-component の DockArea 配色・フォントも `apply_component_theme` で同期。
- DockArea: Inspector 296px、Bottom 168px、フッター 24px（プロジェクト名・BPM/拍子/サンプルレート・ショートカット・プロファイル）。
- パネル見出し 34px、本文余白はトークン参照。
- タイムライン: 左トラック列 168px（series 色チップ、選択トラックは accent-soft）、ルーラー 24px、リージョン面 + 合成波形バー + 選択 2px accent 輪郭、playhead 2px 線 + 上端マーカー。
- ミキサー: マスターバスカードに `fader`、トラック行は選択 accent-soft + 枠、空時は `empty_state`。
- 画面鍵盤: MIDI 48〜72（15 白鍵 + 10 黒鍵）、`key_white`/`key_black`、押下 `accent`/`on_accent`、白鍵の C3/C4/C5 ラベル（C4 は accent）。
- プラグインラック: Daw の `last_error` を `error_card` で表示。
- Score: 警告バナー（`banner`）、アクティブパート選択、左 196px パートレール＋上 58px 音符パレット枠。キャンバス紙面は `surface_alt`、インクは `text`、アクセント/再生カーソルは `accent`/`playhead`、テキストは `FONT_UI`。
- Retro: ON ステップは accent 面、選択列は accent-soft、音名表示。
- プレースホルダ: `empty_state`。

## 4. 同梱フォント資産とライセンス

`assets/fonts/` に SIL Open Font License 1.1 の UI 書体を同梱し、`crates/kss-ui/src/fonts.rs` が `include_bytes!` で埋め込み、起動時（全プロファイル）に `register_ui_fonts` で GPUI テキストシステムへ登録します。登録失敗時は panic せず、フォールバック書体で描画を継続します。

| ファイル | サイズ | SHA-256 | 出典 | ライセンス本文 |
| :--- | ---: | :--- | :--- | :--- |
| `IBMPlexSansJP-Regular.ttf` | 2,396,484 | `372f8bba95f386856ae435dc0e69f08db1cac29bed513d99171a0ae2d307ba2a` | google/fonts `ofl/ibmplexsansjp` | `OFL-IBMPlex.txt` |
| `IBMPlexSansJP-Medium.ttf` | 2,389,060 | `1d09f5e25b19e54b2c55da70de58f9962512c3e07ed7c3e1c9bad77ace5c22e6` | 同上 | 同上 |
| `IBMPlexSansJP-SemiBold.ttf` | 2,388,720 | `5985c29d2d5d444072915cf5874dc80e0a3f5fadbf14a9e3013a03a8fe6d7ff5` | 同上 | 同上 |
| `BarlowCondensed-SemiBold.ttf` | 109,428 | `7b619d14bc2327509a9ef32b0890f709626f7ecc9ff61191c2a4314c5499d2d9` | google/fonts `ofl/barlowcondensed` | `OFL-BarlowCondensed.txt` |
| `JetBrainsMono[wght].ttf` | 187,208 | `48715a42ec242c21e9f02692891e147d022299a52e48d5e413e1a942193ffeda` | google/fonts `ofl/jetbrainsmono` | `OFL-JetBrainsMono.txt` |

既存の音楽フォント Bravura（`Bravura.otf`, `OFL.txt`, `OFL-FAQ.txt`）は [score-subset §10](score-subset.md) の記録のまま維持しています。UI 書体の OFL 本文は配布アーカイブの `licenses/` にも同梱されます（`scripts/package.sh`）。

## 5. T30 視覚・実操作修正（Wayland スクリーンショットレビュー反映）

T29 の実アプリ 976×1040 Wayland スクリーンショット（ローカル `design/app-shots/`、gitignored）を確認し、以下を T30 で修正しました。

- **トップバー/レスポンシブ**: アイコン化した再生/停止/Undo/Redo（Canvas 図形、絵文字なし）、緑の「保存済み」ピル、アイコンのテーマ/終了、タイムコードの行高固定。1100px 未満では初期化/資産バッジを省略し、976px でも右端クリップ・サンプル表示重なりを解消。
- **共通フォント適用**: 全トップレベルパネルの重複見出しを除去し、各パネルルートへ `ui_font()`、数値/パスへ `mono_font()`、タイムコード/音名へ `display_font()` を徹底。
- **右インスペクタ**: デバッグダンプを廃止し、選択リージョンのオフセット/長さ/フェード/開始位置カード＋操作ボタン＋ヒント、未選択時は `empty_state` を表示。
- **DAW タイムライン**: 中央既定タブをタイムライン、下部既定タブを画面鍵盤へ。GUI 起動時のみ（ヘッドレス/スモークは不変）に 1 秒・48,000 samples のデモ音源リージョン「Demo Tone.wav」を追加し、WAV から実ピークを算出して波形・リージョン枠・24px ルーラー・再生線を描画。タイムラインの重複トランスポート/プロジェクトボタンとデバッグ行を整理し、コンパクトな編集ツールバー＋状態バッジへ。
- **ビット低減**: DAW/Retro とも状態ピル（緑 ON / muted OFF）と「ビット低減をONにする/OFFにする」操作ボタンへ統一し、表示と操作の矛盾を解消。
- **画面鍵盤**: `layout_keyboard` の座標を使い、15 白鍵＋10 黒鍵を連続配置して黒鍵を正しく重ねる。白鍵ラベルは `key_black` インクで高コントラストにし、C3〜C5 の全白鍵名を読めるようにした（押下は `accent`/`on_accent`）。
- **Retro**: 上部に SFZ パスバー（パス/未指定・開く/解除）、16 ステップを番号/音名/ベロシティ/ON-OFF/選択枠付きのパッドへ、ツールバーをコンパクト化し、ピアノロール Canvas を領域全体へ拡大。
- **Score**: `LayoutOptions::justify_systems`（既定 `false`、既存 golden 不変）を追加し、Score コンテナの表示設定でのみ有効化。`kss-score-layout` の新 golden `tests/fixtures/justified_layout.golden` と単体テストを追加。`CanvasTransform::fit_scale` を幅フィット優先へ変更し、縦に収まらないページは上端表示（縦スクロール/ページ切替）。空スコアでも 4 小節がページ幅に水平展開される。
- **Bravura 実グリフ描画**: GPUI/cosmic-text が Latin `'m'` を持たない SMuFL フォントを主書体として読み込まない問題を回避するため、同梱 `Bravura.otf` のグリフアウトラインを `ttf-parser` で抽出し Canvas の `Path` として直接描画する（`crates/kss-container-score/src/canvas.rs`）。クレフ・拍子・符頭などが実グリフとして表示される。
- **再撮影確認（2026-12-27, niri）**: `design/app-shots/app-{daw,score,retro}.png` を 976×1040 で再取得。Score は五線・ト音記号/ヘ音記号・4/4・小節線・パートレールが読め、DAW は波形リージョン・ルーラー・再生線・構造化インスペクタ・鍵盤ラベルが確認でき、Retro は SFZ バー/16 パッド/状態表示/鍵盤が確認できる。

## 6. 実装状況と残課題

実装済み:
- §5 トークン全 hex、型/余白/角丸/寸法/モーション、コントラスト単体テスト。
- プリミティブ刷新と追加 API、`tool_button` の状態、`banner` 入場アニメーション（reduced-motion 対応）。
- UI 書体の同梱・登録・フォールバック・ライセンス/ハッシュ記録。
- トップバー、Dock 寸法、タイムライン（実波形ピーク）、ミキサー（fader/empty_state）、画面鍵盤、Retro ステップ/SFZ バー、Score 水平 justify/幅フィット/Bravura アウトライン、プラグイン `error_card`、テーマ切替、キャンバスのトークン追従。
- 既存のキーバインド・マニフェスト・プロファイル・コマンド・スモーク手順は不変。

残課題（意図的に未実装／今後の拡張）:
- ボタン hover/press とテーマ切替の 120ms 補間は、GPUI の `hover`/`active` スタイルが即時適用のため未実装（トークン値は定義済み）。タブ内容の 200ms 切替も DockArea 標準の挙動に委ねています。ドロワー/コマンドパレット等の 300ms/450ms は A Console に存在しないため将来用トークンのみ。
- B 案（常設バス/コマンドパレット）・C 案（インライン展開/テープデッキ）は T29 のスコープ外。
- ローディング進捗バー（プラグイン/SFZ スキャン）は現行アプリに非同期スキャン UI が無いため専用プリミティブ未実装。無効ボタン（`disabled_tool_button`）と `empty_state` / `error_card` は API として提供済み。
- Score のツールバーは多数の既存ボタンを維持するため複数行のままです（音符パレットは 58px の最小高でまとめ、パートレールは 196px）。縦スクロールは既存ホイール/ページ切替に委ね、専用スクロールバーは未実装です。
- 波形はデモ音源（GUI 起動時のみ追加）と実 WAV ピークを描画しますが、波形キャッシュ/非同期デコードは未実装（描画時にデコード）。MIDI リージョンは等間隔ブロック表示です。

## 7. `design/` ディレクトリについて

T28 のモックアップ・仕様（`design/spec.md`, `design/kss-design-mockup.html`, `design/palette.css`, `design/scales.css`, `design/shots/`）はローカル参照資料であり、`.gitignore` の `/design/` でリポジトリのコミット対象外です。実装の正本は本ドキュメントと `crates/kss-ui/src/tokens.rs` / `primitives.rs` です。
