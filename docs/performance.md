# パフォーマンスベースライン

[README](../README.md) / [配布](distribution.md) / [手動検証チェックリスト](manual-checklist.md) / [アーキテクチャ](architecture.md)

## 1. 計測方法

`scripts/perf-baseline.sh` は、ヘッドレス・スモーク（`--smoke --profile daw|score|retro`）を指定回数実行し、スモーク出力に含まれる次の指標を集計します。

| 指標 | 出力行 | 備考 |
| :--- | :--- | :--- |
| 起動＋スモーク経過時間 | `startup+smoke elapsed=...` | Rust の `Duration` 表示（`s` / `ms` / `µs`）を秒へ換算し、中央値を取る |
| ピーク常駐メモリ | `peak_rss=<KiB> KiB` | Linux では `/proc/self/status` の `VmHWM`。非 Linux では `n/a` |
| プラグイン遅延 | DAW 行の `latency=<samples>` | DAW スモークのレイテンシ報告。Score / Retro では `n/a` |

```sh
# 既定: daw/score/retro を各3回、レポートのみ（dist/perf/report.json, report.md）
scripts/perf-baseline.sh
# ベースラインと比較（1.5倍超で REGRESSION 表示。mode=check で失敗終了）
scripts/perf-baseline.sh --baseline dist/perf/report.json --mode check
# 環境差の大きい CI 等では緩める / 回数を変える
KSS_PERF_ELAPSED_RATIO=2.0 KSS_PERF_RSS_RATIO=2.0 scripts/perf-baseline.sh --runs 5
KSS_AUDIO_OUTPUT=null scripts/perf-baseline.sh   # 実オーディオなしで安定化
```

計測対象バイナリは `KSS_APP_BIN`、無ければ `target/release/kernel-sound-studio` → `target/debug/...` の順に探し、無ければ `cargo run -q -p kss-app --` を使います。生ログは `dist/perf/raw/<profile>-<n>.log` に残ります。

## 2. 退行チェックの閾値

- 閾値は**緩め**（経過時間・RSS とも既定でベースライン比 1.5 倍）です。共有 CI ランナー等では環境差が大きく、厳密な閾値は誤検知のもとになるためです。
- 既定モードは `report`（超過しても終了コード 0、`REGRESSION` を表示してレポートに記録）。`--mode check`（`KSS_PERF_MODE=check`）でのみ超過で終了コード 1 になります。
- ベースラインは本スクリプトが出力する `report.json` をそのまま使います。更新は「意図せず速くなった／遅くなった理由を確認したうえで」新レポートを採用してください。
- CI では `.github/workflows/ci.yml` の `perf-baseline` ジョブが report モードで実行し、`dist/perf/` を成果物としてアップロードします（`continue-on-error`。ベースライン比較は未設定のため、現状はレポート中心）。

## 3. 解釈上の注意

- スモーク経過時間は「起動からスモーク完了まで」であり、GUI のフレームレートや実オーディオのレイテンシそのものではありません。
- `peak_rss` はプロセス全体のピークであり、プロファイル初期化のコストも含みます。
- sfizz 実バイナリがある環境では Retro スモークの SFZ レンダ分も時間が増えます。ベースライン比較は同じ環境変数条件で揃えてください。
- リアルタイム音声スレッドの実測（ジッター、xrun 等）は手動検証の対象です（[manual-checklist](manual-checklist.md) 参照）。

## 4. 検証確定（T27）

- 確認実行では `--runs 2 --mode check --baseline dist/perf/report.json` を `KSS_AUDIO_OUTPUT=null`・リリースバイナリで実行し、daw／score／retro の elapsed と peak RSS がすべて閾値 1.5 倍以内（`ok`）で終了コード 0 になりました。レポートは `report.json`／`report.md` に生成されます。
- CI の `perf baseline smoke (ubuntu)` ジョブも report モードで成功し、`dist/perf/` が成果物としてアップロードされます。詳細な手順は [手動検証チェックリスト](manual-checklist.md) の T27 節を参照してください。
