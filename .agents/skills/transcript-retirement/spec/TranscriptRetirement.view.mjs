export const title = "文字起こし結果の削除と手入力字幕の保全";

export function state(v) {
  const rows = Object.values(v.drafts);
  if (rows.length > 1) return "下書きが重複";
  if (v.edited && rows[0] !== "edited") return "編集が失われた";
  if (!v.source && !rows.length) return "入力が消失";
  if (v.ledger === "live") return "元入力あり";
  if (v.ledger === "complete") return v.source ? "元入力が残った" : "下書きの保全完了";
  const draft = v.edited ? "編集済み下書き" : "下書き";
  const data = !v.source ? draft : rows.length ? "元入力と" + draft : "元入力のみ";
  return (v.pc === "idle" ? "復旧待ち " : "処理中 ") + data;
}

export function step(action) {
  return {
    RetireJobs: "台帳に削除を記録",
    DetachAiResult: "下書きを保存",
    RemoveReviewInput: "元入力を削除",
    FinishJobCleanup: "後処理を完了",
    Interrupt: "処理が中断",
    Recover: "削除処理を再開",
    EditDraft: "下書きを編集",
    Done: "完了",
  }[action];
}
