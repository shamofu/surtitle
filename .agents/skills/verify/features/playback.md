# 再生と字幕

教材を再生し、字幕の行から対応する場面に移動する。複数の字幕を読み込んだときは以前の版を復元できる。

## Sub-features

- `transport` は一時停止、シーク、全画面と復帰を確認する。
- `subtitles` は音声トラック、埋め込み字幕、SRT と WebVTT、版の復元を確認する。
- `overlay` は動画とダイアログの重なり、クリックの届く範囲を確認する。

## How to get to it (user POV)

- 登録直後のプレイヤーか、ライブラリの作品名から開く。再生ボタン、映像のクリック、スペースキーで再生を切り替える。左右キーやホイールで移動し、全画面ボタンまたは F と Esc で表示を切り替える。
- 「Transcript」で行を再生し、映像の下の字幕を読む。教材の管理画面から音声と字幕を変更する。
- 動画上で設定や通知履歴を開閉する。

## Driving it with surtitle-verify

Preconditions: [教材の登録](media.md)を終え、今回の作品を開く。個別操作では動画が停止した状態から始める。

```powershell
& $v wait -Session $s -Id play-toggle -Name Play
& $v click -Session $s -Id play-toggle
& $v wait -Session $s -Id play-toggle -Name Pause
& $v snapshot -Session $s -Name playing
& $v click -Session $s -Id play-toggle
& $v wait -Session $s -Id play-toggle -Name Play
& $v snapshot -Session $s -Name paused
```

再生位置が進み、一時停止後に止まることを画面でも確認する。次の操作には[回帰テスト](README.md)を使う。

- `-Scenario 10-learning` の後半は映像の物理クリックとホイールを操作する。再生位置が変わり、全画面を終了するとウィンドウが元のサイズに戻る。
- `-Scenario 50-drop-and-retry` はスペースキー、右キー、F、Esc を使う。再生位置が進み、全画面からナビゲーションが戻る。
- [`-Scenario 20-media`](../../../../native/windows/ui-e2e/scenarios/20-media.ps1) は音声を変更し、埋め込み字幕、SRT、WebVTT（`Alternate edition.`）を順に読み込む。`restore-subtitles-0` で SRT を選び、`confirm-media-change` で確定する。`Subtitle version changed` を確認し、教材を開き直して行を再生する。`caption-accessible-text` は SRT の `Window test: the first sentence.` と一致する。
- `-Scenario compositor` は動画の上にダイアログや通知履歴を表示する。開閉前後の画像と入力先を確認する。

## Gotchas

狭い画面では「Watch」に切り替えて字幕を読む。キー入力は編集欄にフォーカスがあるとプレイヤーに届かない。通常の `snapshot` は重なりを測るテストの代用にはならない。ピクセル検査ではウィンドウ全体を 1 台のモニターに収める。
