# 設定とデータ移行

表示や言語を変更して次回起動時の値を確認する。字幕やカードを書き出し、学習データをバックアップから復元する。

## Sub-features

- `settings` は表示言語、テーマ、動きの軽減、モデル選択を確認する。
- `export` は各形式の保存先とファイルの中身を確認する。
- `restore` は復元直後と再起動後のライブラリを確認する。

## How to get to it (user POV)

- 上部の「Settings」から「Appearance」を開く。テーマはタイトルバーからも切り替えられる。
- ライブラリの「Backups & export」、設定のデータ画面にある「Export or restore」、または教材のツールから書き出し画面を開く。幅が狭い場合は「その他」を確認する。
- 復元は「Restore」からバックアップを選択して確定する。

## Driving it with surtitle-verify

Preconditions: [個別操作](../SKILL.md)は新しい模擬プロファイルで始める。書き出しと復元は専用のテストデータだけを使う。

```powershell
& $v click -Session $s -Id nav-settings
& $v click -Session $s -Id settings-tab-appearance
& $v wait -Session $s -Id settings-tab-appearance -Name Appearance
& $v db -Session $s -Out english
& $v click -Session $s -Name 日本語
& $v wait -Session $s -Id settings-tab-appearance -Name 表示
& $v db -Session $s -Out japanese
```

`preferences.locale` が `en` から `ja` に変わることを確認する。再起動や別の入口には次の[回帰テスト](README.md)を使う。

- `-Scenario 40-settings` は日本語から英語に戻し、再起動後に言語、ライトテーマ、動きの軽減、文字起こしと翻訳の各モデルを検査する。
- `-Scenario caption` はタイトルバーのテーマ切り替え、通知履歴、ドラッグ時の誤操作を複数の幅で検査する。
- `-Scenario 30-transfer` は教材の `study-rail-tools` から `study-export` を開く。保存ダイアログを取り消した後で書き出す。表示された保存先、SRT と VTT の字幕と時刻、CSV と TSV の表現、JSON の教材・カード・履歴、ZIP の `learning.json` と音声を確認する。
- 同じ[移行シナリオ](../../../../native/windows/ui-e2e/scenarios/30-transfer.ps1)で ZIP を選び直し、`confirm-restore` を押す。復元直後に作品名が現れ、再起動後も残る。

## Gotchas

`30-transfer` は学習と字幕の準備も実行する。空のプロファイルだけでは書き出すカードがない。再起動してから初めて作品が見える場合は復元直後の表示が失敗している。生成したファイルを証拠に使う場合は一時領域を片付ける前に今回の記録先へコピーする。
