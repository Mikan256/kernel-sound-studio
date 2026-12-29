# Architecture Decision Records（ADR）

[README](../../README.md) / [アーキテクチャ](../architecture.md)

各 ADR は Status / Date / Context / Decision / Consequences / Alternatives / Open Questions を備えます。

| ADR | タイトル | Status |
| :--- | :--- | :--- |
| [ADR-0001](0001-thin-rust-core-single-gpui-app.md) | 薄い Rust コア＋単一 GPUI アプリ | Accepted |
| [ADR-0002](0002-compile-time-container-profiles-external-worker.md) | コンパイル時組込コンテナとプロファイル（DAW/Score/Retro）遅延初期化、重処理のみ外部 Worker | Accepted |
| [ADR-0003](0003-gpui-stack-wayland-no-webview.md) | GPUI スタック（gpui=0.3.0＋gpui-component=1.1.0）、Wayland 必須、WebView 不採用 | Accepted |
| [ADR-0004](0004-score-engraving-from-scratch.md) | 譜面を一から作成する／純 Rust ヘッドレスレイアウト（GPUI から分離） | Accepted |
| [ADR-0005](0005-non-destructive-media-time-tempo-command-undo.md) | 非破壊メディア、時間/テンポ、コマンド Undo | Accepted |
| [ADR-0006](0006-licensing.md) | ライセンス方針（依存・フォント・プラグイン SDK・外部エングレーバ） | Accepted |
| [ADR-0007](0007-audio-engine-sfz-clap.md) | 音声エンジンと SFZ/CLAP 統合（sfizz スパイク結果） | Accepted |
| [ADR-0008](0008-sfz-playback-sfizz-render-worker.md) | SFZ 再生統合（外部 sfizz_render ワーカー）と Retro ワークフロー | Accepted |
| [ADR-0009](0009-sfz-clap-worker-and-retro-pattern.md) | 実 SFZ CLAP ワーカー統合と Retro ステップパターン | Accepted |
| [ADR-0010](0010-distribution-and-sfizz-bundling.md) | 配布形態と sfizz 同梱方針（ダウンロード取得・都度ビルド） | Accepted |
| [ADR-0011](0011-vst3-sdk-worker-license.md) | VST3 SDK ワーカー統合とライセンス実測（MIT） | Accepted |
| [ADR-0012](0012-mad-audio-support.md) | 音MAD 音声 MVP の採用手法（Audio-only・WAV 組込・任意 ffmpeg・決定論的 OLA） | Accepted |
