# 学習ノートと復習

字幕や AI の提案を候補として保存し、内容を編集して音声付きカードを作る。復習では答えを隠し、表示してから評価する。

## Sub-features

- `capture` は字幕と AI の結果から候補を保存する。
- `card` は候補の原音を確認し、表現と意味を編集してカードにする。
- `review` は答えの表示、評価、取り消し、教材への復帰を確認する。
- `manage` は既存カードの編集、復習の一時停止と再開、削除を確認する。

## How to get to it (user POV)

- 再生画面の「Save as candidate」または S で現在の字幕を保存する。AI の結果からは「Save to candidates」を押す。
- 上部の「Study notebook」、再生中の B、保存後の「Open notebook (B)」から学習ノートを開く。「Candidates」で候補を編集し、「Cards」で保存済みカードを管理する。
- 上部の「Review」または学習ノートの復習ボタンから復習を始める。答えを表示し、評価後は取り消しボタンまたは Z で戻す。

## Driving it with surtitle-verify

Preconditions: `10-learning` はテスト動画、模擬文字起こし、候補の作成を自動で準備する。専用の対話デスクトップでウィンドウ全体が見えるようにする。

```powershell
pwsh -NoProfile -STA -File native/windows/ui-e2e.ps1 -Scenario 10-learning
```

[学習シナリオ](../../../../native/windows/ui-e2e/scenarios/10-learning.ps1)で次の変化を追う。

1. `nav-cards` と `notebook-candidates` を開き、`source-preview-audio` で原音を試す。表現を `practice phrase` に変更し、意味を入力して `save-source` から保存する。`notebook-review` が有効になる。
2. `review-reveal` を押す前は答えと評価ボタンが UI Automation に現れない。表示後に `review-rate-good` で評価し、`review-undo` で同じカードに戻る。
3. 再評価後に `review-return` で元の教材に戻る。`player-viewport` が見えることを確認する。

[個別操作](../SKILL.md)で保存を追う場合は、前後で `& $v db -Session $s -Out before-card` と `& $v db -Session $s -Out after-card` を実行し、候補、カード、音声付きカード、復習履歴の件数を操作に応じて照合する。AI 経由の保存は[場面学習](scene-study.md)で確認する。

カード管理は `-Scenario 50-management` で検査する。日本語 IME の入力と取り消しを確認するときは、このシナリオに `-JapaneseIme` を加える。

## Gotchas

`-SeedFixture` には復習期限を迎えたカードがあるが、保存済みの音声クリップはない。プレビューやカード作成の検証には `10-learning` を使う。候補への保存とカードへの保存は別の操作で、候補だけの段階ではカードや復習件数の増加を期待しない。
