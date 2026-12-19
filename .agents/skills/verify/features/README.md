# 検証する操作を選ぶ

[共通手順](../SKILL.md)で Windows の前提条件と隔離方法を確認する。変更に関係する行だけ開き、対象の入口を選ぶ。表のシナリオはそれぞれ独立して指定できる。

| 利用者の操作 | 実機テストの指定 |
|---|---|
| [教材の登録と管理](media.md) | `core`、`multi`、`50-drop-and-retry`、`50-management` |
| [再生と字幕](playback.md) | `10-learning`、`20-media`、`50-drop-and-retry`、`compositor` |
| [模擬 AI による場面学習](scene-study.md) | `verify-scene-study.ps1` で推薦と保存。`15-text-ai` で文字起こし・翻訳・直接選択、`faults` で送信中断後の復旧を検証する。 |
| [学習ノートと復習](notebook.md) | `10-learning`、`50-management` |
| [設定とデータ移行](settings-transfer.md) | `40-settings`、`30-transfer`、`caption` |

## 実行方法

機能別の例では `$v` は個別操作用のスクリプト、`$s` は今回のセッションファイル、`$run` は起動結果を指す。共通手順の `try` 内で使う。既定の模擬プロファイルは英語で始まる。

既存の回帰テストを使う場合は個別セッションを終了し、リポジトリ直下で次のように実行する。`-ListOnly` は前提となる操作も表示する。実行するシナリオは [plan.ps1](../../../../native/windows/ui-e2e/plan.ps1) が組み立てる。

```powershell
pwsh -NoProfile -File native/windows/ui-e2e.ps1 -Scenario 40-settings -ListOnly
pwsh -NoProfile -STA -File native/windows/ui-e2e.ps1 -Scenario 40-settings
```

## 判定と記録

- 操作の入口ごとに、実行コマンド、前後の変化、保存結果を記録する。別の入口で成功しても未実行の入口は未確認とする。
- 教材や入力環境が足りない場合はその前提と失敗した操作を残す。期待値や対象を変えて合格にしない。
- 回帰テストでは終了コードと `work/test-results/ui-e2e/` 内の該当実行の `scenarios.json` を確認する。失敗時は `failure.json` と画面記録も確認する。成功時も画像や詳細な保存値が必要なら個別操作を使う。別の実行の記録を混ぜない。
