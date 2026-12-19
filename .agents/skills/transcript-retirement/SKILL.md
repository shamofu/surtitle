---
name: transcript-retirement
description: Surtitle で AI の文字起こし結果を削除したときの手入力字幕の保全を検証する。削除記録、下書きへの移行、元入力の削除、再起動後の復旧、下書きの再編集を変更するときに使う。
---

# 文字起こし結果の削除と復旧

削除中に停止しても保存済みの手入力が残り、復旧を繰り返しても下書きが増えず、後から保存した編集が残る。順番を誤ると、利用者の字幕が消えたり、古い本文に戻ったりする。

## 検査する

リポジトリのルートで実行する。[検査環境](../../../docs/testing.md#形式検証)の Python 3、Java、TLA+ tools v1.7.4 とデスクトップ版の Rust ビルド環境を使う。テスト専用の一時 DB を使い、有料 API を呼ばない。

```sh
python verification/check.py transcript-retirement
```

[モデル](spec/TranscriptRetirement.tla)と[設定](spec/TranscriptRetirement.cfg)を検査し、`e2e-test` を有効にして[実装のテスト](../../../crates/desktop/src/application/transcript/automatic_tests.rs)を2本実行する。失敗や対象テスト0件は未通過。TLC の結果は合否にかかわらず pstack の `/statechart` で同じ設定と [view](spec/TranscriptRetirement.view.mjs) を指定して読む。図は同じ保存状態に見える処理位置をまとめる。

## 書き込みの境界を照合する

照合済みの製品コードは `24e84208d1965569a9192ee95fb42071db6ea026`。以下は別々に確定する書き込み。途中で中断すると、確定した行は残り、実行位置だけが失われる。

| 確定した操作 | 元入力 | 下書き | 復旧待ち | 対応する実装 |
|---|---|---|---|---|
| RetireJobs | あり | なし | あり | [retire_jobs](../../../crates/ai/src/ledger/deletion.rs) が削除記録と復旧待ちの行を同じトランザクションで保存 |
| DetachAiResult | あり | 1件 | あり | [detach_ai_result](../../../crates/core/src/store/transcript.rs) が同じ ID の既存行を残す |
| RemoveReviewInput | なし | 1件 | あり | [remove_retired_review_inputs](../../../crates/core/src/workspace.rs) が作業用 DB の元入力を削除 |
| FinishJobCleanup | なし | 1件 | なし | [finish_job_cleanup](../../../crates/ai/src/ledger/deletion.rs) が復旧待ちの行を削除 |

[delete_job と cleanup](../../../crates/desktop/src/application/transcript/deletion.rs) が順序を決める。`add_raw_rows` と `detached_row` が再試行でも同じ ID を作る。元入力と下書きの一時的な共存は正常。学習用 DB のロックは下書き保存から元入力削除まで続く。失敗でロックが外れた後の [save_editor_draft](../../../crates/core/src/store/editor_drafts.rs) による編集を扱う。[起動時](../../../crates/desktop/src/application/mod.rs)に `recover` が `pending_job_cleanup` を読み、最初からやり直す。

- `InputSurvives` は元入力か保存済みの内容が残ること、`AtMostOneDraft` は下書きが最大1件であることを調べる。
- `EditSurvives` は編集済みの内容が残ること、`CleanupComplete` は完了時に元入力がなく下書きが1件あることを調べる。
- 対象は1教材、1ジョブ、保存済みの `transcript_review` 1行、本文の編集1回。教材と学習データの世代は不変。未保存の入力、明示的な破棄、教材削除、DB破損、障害が続く場合の復旧完了は範囲外。

## 失敗を切り分ける

`retirement_preserves_review_input_across_cleanup_failures` は下書きの挿入、元入力の削除、復旧待ちの行の削除を1か所ずつ失敗させ、表の各状態と再起動2回後の内容を読む。`retired_result_finishes_cleanup_after_restart_and_preserves_editable_local_content` は削除記録を確定した直後から復旧する。

使い捨てのコピーでモデルと Rust に次の変更を別々に加え、対応する反例とテスト失敗を確認する。

1. 元入力を先に削除する。下書き保存に失敗すると両方が消える。
2. 同じ ID の下書きを上書きする。下書き保存 → 元入力削除に失敗 → 下書きを編集 → 復旧で古い本文に戻る。

反例を実装で順に再現し、最初に違う行と書き込みを示す。実装でも起きる場合は手順を報告する。モデルだけで起きる場合はロックや書き込みの境界を再確認する。検査を緩めたり製品を無断で変更したりしない。

対象が変わったら `/maintain-formal-verification-skill` で照合点からの差分を確認する。意図的な変更を戻してモデルとテストを再実行し、対応を確認したコミットだけを新しい照合点にする。
