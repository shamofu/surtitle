# 模擬 AI による場面学習

字幕から学ぶ場面を探し、生成された訳と意味を確かめて学習ノートの候補に保存する。

## Sub-features

- `recommend` は推薦と学習内容の生成が別々の承認を必要とすることを確認する。
- `save` は初めて保存した候補の件数と内容を確認する。
- `direct` は字幕の直接選択、翻訳、文字起こしを確認する。
- `recovery` は送信中断後に結果不明の表示を確認し、再送せずに閉じられることを確かめる。

## How to get to it (user POV)

- 字幕付きの教材で「学ぶ場面」を開き、推薦を承認する。場面を再生して選び、生成を承認してから「候補に保存」を押す。
- 字幕のメニューや現在の字幕の「この場面を学ぶ」、または M で場面を直接指定する。表現を選択した場合もここから解説を依頼できる。
- 教材管理のツールから翻訳を開く。字幕がない教材では字幕欄から文字起こしを開く。
- 送信中にアプリが終了した場合は、再起動して上部の「Activity」を開き、結果不明の依頼を確認する。

## Driving it with surtitle-verify

Preconditions: [共通の起動条件](../SKILL.md)を満たし、別の UI 検証を終了しておく。以下のスクリプトは独自に空のプロファイルを作る。

```powershell
pwsh -NoProfile -STA -File .agents/skills/verify/scripts/verify-scene-study.ps1
```

[場面学習の検証](../scripts/verify-scene-study.ps1)はテスト動画を登録し、`We ran out of milk.` を含む SRT をファイル選択画面から読み込む。表示された `work/test-results/verify/<実行ID>/` の `steps.jsonl` で次の累計と、同じ段階の画像・UI 情報・DB 記録を照合する。

| 操作 | 承認 | 模擬送信 | 候補 |
|---|---:|---:|---:|
| 字幕を読み込み、推薦の確認画面を開く | 0 | 0 | 0 |
| 推薦を承認して結果を開く | 1 | 1 | 0 |
| 再生・選択して生成の確認画面を開く | 1 | 1 | 0 |
| 生成を承認して訳と意味を表示する | 2 | 2 | 0 |
| 候補に保存する | 2 | 2 | 1 |

全段階で結果不明（`unknown`）は 0 件。`candidate.json` は保存直後の `learning.sqlite` から読み取る。原文、`模擬訳：We ran out of milk.`、`模擬の語義` が生成画面と一致することを確認する。この手順では再起動後の候補は検証しない。

直接選択には `pwsh -NoProfile -STA -File native/windows/ui-e2e.ps1 -Scenario 15-text-ai` を使う。[このシナリオ](../../../../native/windows/ui-e2e/scenarios/15-text-ai.ps1)では文字起こし、翻訳、字幕メニューからの生成も行うため、推薦前は 3 件、推薦後は 4 件、最後は 5 件になる。

中断時は[`-Scenario faults`](../../../../native/windows/ui-e2e/fault-recovery.ps1) を使う。模擬送信が記録された後にテスト用プロセスだけを終了し、再起動後に `nav-activity` から `unknown-state-*` を確認する。`Acknowledge outcome` を押し、次の起動でも確認済みで、承認と模擬送信が各 1 件のままであることを確かめる。

## Gotchas

- 模擬実行でもボタンには `(paid)` と表示される。各承認前に `Test AI · no external sends` と、推薦の `gemini-decision-2` または生成の `gemini-offline-fixture` がそろわなければ止める。
- 狭い画面では「Watch」で再生状態を確認して「Scenes」に戻る。保存ボタンが隠れているときは「Review with audio」の上で下へスクロールし、下部の「Close」より上にボタンを表示する。場面学習のコマンドに `-Compact` を付けると、840 × 443 論理ピクセルでこの経路を検証できる。
- 既存の候補を再利用しても `Saved to candidates` が表示される。新規保存の検証では空のプロファイルから始め、件数の変化も必要。
- 場面の推薦と生成の手順に、直接選択や翻訳の結果を混ぜない。
- 失敗した場合は `failure.txt` と最後に成功した段階を確認する。起動後なら `failure.png`、`failure.uia.txt`、`failure.db.json` も参照する。終了結果は `cleanup.json` に残る。
