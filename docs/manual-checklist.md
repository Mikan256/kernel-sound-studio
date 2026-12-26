# 手動検証チェックリスト

[README](../README.md) / [配布](distribution.md) / [パフォーマンス](performance.md)

自動テスト（`cargo test --workspace`、スモーク、ヘッドレス Wayland スクリーンショット、性能ベースライン）では代替できない項目です。リリース前に該当環境で確認し、`dist/` の成果物やスクリーンショットと一緒に記録してください。

## Linux / Wayland 実機

- [ ] Wayland セッションで GUI が起動し、daw / score / retro の各プロファイルへ切り替えられる
- [ ] `WAYLAND_DISPLAY` 未設定時は理由を表示して終了する（X11 フォールバックしない）
- [ ] マウス操作: 譜面の音符選択・ドラッグ（音高変更）、DAW タイムラインのリージョン移動・トリム、マウスホイールでのスクロール／ズーム
- [ ] キーボード操作: 音符入力モード、画面鍵盤、ショートカット（Undo/Redo 等）
- [ ] IME: 歌詞入力で日本語 IME の変換が通り、確定テキストが譜面へ入る
- [ ] ファイルダイアログ: WAV / MusicXML / プロジェクト（`.kssproj`）の開く・保存（Wayland は portal 経由）
- [ ] マルチモニタ / HiDPI: ウィンドウが画面比率に収まり、文字・譜面が滲まない

## オーディオ実機

- [ ] 実出力デバイスで DAW / Score / Retro / 音声編集の再生が聞こえ、停止・シーク時にクリック音が無い
- [ ] 画面鍵盤と外部 MIDI デバイス（接続可能な場合）の両方で試聴音が鳴る。MIDI デバイスが無い環境では状態表示のみで起動が継続する
- [ ] 実 `sfizz_render` / `sfizz.clap`＋`kss-clap-worker` で SFZ 音が聞こえる（環境変数 `KSS_SFIZZ_RENDER` / `KSS_SFIZZ_CLAP` / `KSS_CLAP_WORKER`）。無い環境では明示エラー／理由付きスキップになる
- [ ] 長時間再生しても音切れ・ジッターが目立たない（可能なら性能ベースラインの生ログも保存）

## Windows 実機

- [ ] `cargo build --workspace` と GUI 起動、`--smoke` の各プロファイル
- [ ] 配布 ZIP（`scripts/package.sh windows` の成果物）が展開でき、実行ファイルが起動する
- [ ] 実オーディオ出力・MIDI 入力（`midir`）の接続確認
- [ ] sfizz 同梱可否: `sfizz_render.exe` が同梱された場合の SFZ 再生（`sfizz.clap` の Windows 自動取得は未対応、`kss-clap-worker` の Windows ビルドは未整備）

## 互換オラクル

- [ ] MuseScore 往復: MusicXML インポート → 表示・編集 → エクスポート → MuseScore で再インポートして記譜が保たれる
- [ ] Verovio オラクル（CI の Linux ジョブ。`KSS_VEROVIO_DIR` 設定時）: レイアウトが基準と比較できる。ダウンロード失敗時は理由付きスキップであること
- [ ] sfizz 実機オラクル: 固定サンプルでの `sfizz_render`／CLAP 経路の非無音レンダと状態保存→復元（自動テストは `KSS_SFIZZ_*` 環境変数がある環境でのみ実行）

## ヘッドレス Wayland スクリーンショット

- [ ] `scripts/screenshot-wayland.sh`（Xvfb＋weston x11-backend、撮影は X11 root ウィンドウを ImageMagick `import`）を実行し、PNG が `dist/screenshot/` に生成される。weston は wlr-screencopy 非対応のため grim では撮影できない。`weston` / `Xvfb` / 撮影ツール（`import` または `xwd`＋`convert`）が無い環境では SKIP 理由が表示され、成功と誤認しない
- [ ] ベースライン PNG との比較（ImageMagick `compare` がある場合のみ画素差。無い場合は寸法のみ）
- [ ] CI の `wayland-screenshot` ジョブ成果物（`continue-on-error` のため失敗時はログと `weston.log` / `app.log` を確認）
