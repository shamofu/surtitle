---
name: ai-dispatch-ledger
description: Surtitle の Vertex AI 有料送信の台帳を検証する。承認、予約、送信許可、HTTP 429 の再試行、結果不明、再起動、精算またはジョブ削除を変更するときに使う。
---

# 有料送信の台帳

1件でも送信結果が未確定なら、承認済みの別ジョブも新しい送信を予約できない。ここを通り抜けると、前回の請求を確認できないまま次の費用が発生し得る。

## 検査する

リポジトリのルートで実行する。[検査環境](../../../docs/testing.md#形式検証)の Python 3、Java、TLA+ tools v1.7.4 と Rust を使う。実際の Vertex AI には接続しない。

```sh
python verification/check.py ai-dispatch-ledger
```

[モデル](spec/AiDispatchLedger.tla)の3設定、Rust の `ledger_spec`、`ledger::`、`model_boundary_replay` を確認する。失敗や対象テスト0件は未通過。TLC の結果は合否にかかわらず pstack の `/statechart` で各設定と [view](spec/AiDispatchLedger.view.mjs) を指定して読む。図は同じ表示になる状態をまとめる。図がない大きな設定も検査結果を読む。

- [通常](spec/AiDispatchLedger.cfg)は1ジョブで再試行上限が0回または2回。[図用](spec/AiDispatchLedger_chart.cfg)は1ジョブで1回。
- [競合](spec/AiDispatchLedger_multi.cfg)は2ジョブで各1回まで再試行する。承認世代の合計は2以下。削除時はそのジョブの世代を0に戻す。
- いずれも各ジョブは1リクエスト、最大2承認世代。予約の排他、許可と試行回数、結果不明、429後の再試行、二重精算、世代と削除の境界を検査する。実額、通信先の挙動、任意件数の一括処理、待ち時間の長さ、最終的な完了は範囲外。

## 実装と照合する

照合済みの製品コードは `24e84208d1965569a9192ee95fb42071db6ea026`。以下は `crates/ai/src/` 配下。モデル内の関数名は [ledger_spec](../../../crates/ai/tests/ledger_spec.rs) でも検査する。関数の意味とトランザクションの境界は差分を読んで照合する。

| モデルの操作 | 確認する処理 |
|---|---|
| 承認・停止・取消 | `ledger/approval.rs` の `approve_retry_scoped_at`、`pause`、`cancel` |
| Reserve・DeferForPacing | `ledger/dispatch.rs` の `reserve_next_inner`、`defer_unsent_for_pacing`。同じ予約トランザクションで `ledger/accounting.rs` の `has_unknown_attempt`、`has_blocking_attempt` が全ジョブを調べる |
| ValidateDispatch → TransportSend | `ledger/dispatch.rs` の `validate_dispatch` が `dispatched_at_ms` を確定した後、`vertex.rs` の `execute_observed_with_io` が通信を開始する。この間に停止しても復旧時は結果不明になる |
| Handle429・遅れて戻る処理 | `ledger/retries.rs` の `handle_429_at`、`check_generation` と `vertex.rs` の `check_current_reservation` |
| SaveEvidence・精算・復旧 | `ledger/transcript_evidence.rs` の `record_transcript_evidence_inner`、`ledger/settlement.rs` の `finish_attempt`、`release_unsent`、`recover_interrupted`、`acknowledge_unknown`。応答の保存後も使用量が不明になり得る |
| RetireJob | `ledger/deletion.rs` の `retire_jobs`。削除後の手入力は [transcript-retirement](../transcript-retirement/SKILL.md) で検査する |

## 失敗を切り分ける

`UnknownBlocksDispatch` の反例は、AとBを承認 → Aを予約・送信 → Aの結果が不明 → Bを予約、の順で読む。最後の予約は `UnknownOutcome` で拒否されるはず。利用者の確認だけではAを再送しない。[台帳テスト](../../../crates/ai/src/ledger/tests.rs)の `unknown_dispatch_blocks_an_already_approved_job_until_review` と[通信境界の再現テスト](../../../crates/ai/src/vertex/fault_tests/model_boundary_replay.rs)で照合する。

反例を実装で順に再現し、差が出た最初の操作と永続化の時点を示す。実装でも起きる場合は手順を報告する。モデルだけで起きる場合は遷移と前提を再点検する。検査を緩めたり製品を無断で変更したりしない。

対象が変わったら `/maintain-formal-verification-skill` で照合点からの差分を確認する。使い捨てのコピーで ReserveJob の `~HasUnknown` と Rust の予約時の結果不明チェックを別々に外し、競合設定と台帳テストがそれぞれ失敗することを確認する。元に戻して全設定とテストを再実行し、対応を確認したコミットだけを新しい照合点にする。
