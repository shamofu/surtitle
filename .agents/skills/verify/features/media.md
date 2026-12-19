# 教材の登録と管理

動画や音声をライブラリに登録し、登録後にファイルの場所を変更したり教材を除外したりする。

## Sub-features

- `single` はファイル選択の取り消しと、最初の教材の登録を確認する。
- `batch` は複数選択、ドロップ、重複判定、失敗行の再試行を確認する。
- `manage` は参照先の変更と、元ファイルを残したままの除外を確認する。

## How to get to it (user POV)

- 空のライブラリで「Open video or audio」を押す。
- ライブラリの「Import options」でファイルを選んで追加するか、タイトルを確認してから追加する。幅が狭い場合はその他のメニューを開く。
- エクスプローラーからライブラリにファイルをドロップする。
- 登録済みの教材の管理画面で参照先を変更するか、ライブラリから除外する。

## Driving it with surtitle-verify

Preconditions: [共通手順](../SKILL.md)の空プロファイルと `-GenerateVideo` を使う。以下は取り消した後、同じ動画を登録する手順。

```powershell
& $v click -Session $s -Id library-empty-action
& $v file-dialog -Session $s -Cancel
& $v click -Session $s -Id import-close
& $v wait -Session $s -Id library-empty-action -Enabled
& $v db -Session $s -Out cancelled
& $v click -Session $s -Id library-empty-action
& $v file-dialog -Session $s -Paths $run.fixtureVideo
& $v wait -Session $s -Id play-toggle -Name Play
& $v click -Session $s -Id nav-library
& $v wait -Session $s -Id 'study-*' -Name ([IO.Path]::GetFileNameWithoutExtension($run.fixtureVideo))
& $v db -Session $s -Out imported
```

`mediaCount` は取り消し後に 0、登録後に 1。作品名が一致し、登録だけでは `aiAttemptsDispatched` が増えないことを確認する。

別の実行では[回帰テスト](README.md)を使う。

- `-Scenario multi` は `library-add-media`、`import-review-files` から 2 件を登録する。再起動後に両方の作品名が残る。
- `-Scenario 50-drop-and-retry` は重複と空ファイルをドロップする。失敗したファイルを修復し、`import-retry` 後に重複なく追加できる。
- `-Scenario 50-management` は参照先を変更してから除外を取り消し、再度除外する。教材の行が消え、元ファイルと変更先の両方が残る。

## Gotchas

`-SeedFixture` は登録を済ませている。登録そのものの確認には使えない。複数の作品がある場合は `study-*` をタイトルで絞り、その ID の末尾を使って `manage-media-` の対象を特定する。ダイアログには今回の絶対パスだけを渡す。
