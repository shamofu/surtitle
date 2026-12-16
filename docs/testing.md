# 検証

Windows と [Linux Dev Container](../.devcontainer/README.md) で、指定版の Rust、cargo-nextest、cargo-deny を用意し、リポジトリ直下で実行します。[CI](../.github/workflows/ci.yml)

```sh
cargo build --locked --package surtitle
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo nextest run --workspace --all-features --locked --profile ci --no-tests fail
cargo nextest run -p surtitle-ai --no-default-features --locked --profile ci-no-default --no-tests fail
cargo test --workspace --all-features --locked --doc
cargo test -p surtitle-ai --no-default-features --locked --doc
cargo deny check licenses bans sources
```

## Windows 実機

対話可能なデスクトップで `SURTITLE_TEST_FFMPEG` に FFmpeg の絶対パスを指定し、同じディレクトリに ffprobe を置きます。日本語 IME を検査する場合は UI テストに `-JapaneseIme` を追加します。ピクセル測定には対象ウィンドウ全体が一つのモニターに映る状態が必要です。

```powershell
pwsh -File native/windows/native-prepare.ps1 -WithDevModel
cargo build -p surtitle --example native_host --features e2e-test --locked
$env:SURTITLE_NATIVE_HOST = (Resolve-Path work/target/debug/examples/native_host.exe).Path
$env:SURTITLE_RESOURCE_DIR = (Resolve-Path work/resources).Path
cargo test -p surtitle --lib --features e2e-test --locked player::native::composition_tests -- --ignored --test-threads=1
cargo test -p surtitle --test native_host_pixels --locked -- --ignored --nocapture
cargo test -p surtitle --lib --features e2e-test --locked ui::tests::notebook_flow -- --ignored --test-threads=1
pwsh -NoProfile -File native/windows/ui-e2e.ps1 -Affected -ListOnly
pwsh -NoProfile -STA -File native/windows/ui-e2e.ps1 -Affected
```

`-Affected` は既定で `HEAD` と作業ツリーを比較します。ステージ済み・未ステージ・未追跡のファイルが対象です。ブランチ全体を確認する場合は `-BaseRef origin/main` を追加します。`-ListOnly` はビルド前に必要な準備と実行順を表示します。`-Verbose` を加えると、各ファイルがどのシナリオを選んだか確認できます。

| 確認したい変更 | 実行の指定 |
|---|---|
| 場面推薦と学習 | `-Scenario 15-text-ai`。外部送信のない模擬 AI で翻訳、直接選択、推薦、原音の再生、一括生成、学習ノートへの保存を行い、承認前後の送信回数を確認します。 |
| タイトルバーの通知・ドラッグ | `-Scenario caption`。幅840pxと1120pxでタブ、通知履歴、処理状況、テーマ切替を操作し、各ボタン上からドラッグしても誤操作が起きないことを確認します。1120pxが画面に収まらない場合のみ1000pxで検査し、1000pxでも収まらなければテストは失敗します。 |
| 字幕の切替と通知履歴 | `-Scenario 20-media`。840×443pxで字幕切替の結果と「閉じる」の位置を確認し、ダイアログを閉じてから履歴を開きます。 |
| 設定の修正 | `-Scenario 40-settings`。空のライブラリで設定を変更し、再起動後の値も検査します。複数指定は `-Scenario 40-settings,caption` です。 |
| 映像とダイアログ・通知履歴の重なり | `-Scenario compositor`。動的テクスチャと子ウィンドウで開閉前後を撮影し、映像の復帰とクリックの届く範囲を確認します。 |
| 統合確認 | 引数を省略して全シナリオを実行します。 |

タイトルバーの通知は表示から5秒でベルに戻ります。表示時間と連続通知による延長はGPUIのテスト用時計で検証します。Windows E2Eでは通知が消えるのを待たずに操作し、通知の内容は履歴で確認します。

Windows CI は PR で差分に対応するシナリオを実行し、共通 UI・依存関係・分類できない変更は全件を実行します。`main`・リリースタグ・手動実行も全件が対象です。結果と所要秒数は `work/test-results/ui-e2e/<実行ID>/scenarios.json` に保存します。

個別操作の前提条件は `pwsh -NoProfile -STA -File .agents/skills/verify/scripts/surtitle-verify.ps1 doctor` で検査します。映像の位置検査では、意図的にずらした目印を検出した後、6か所以上で計24フレーム以上を測ります。すべてのフレームで映像と UI の中心のずれが1物理ピクセル以内なら合格です。

上の2つの `cargo test` は既定で WARP を使用します。実機 GPU でも検証するには、PowerShell で `$env:SURTITLE_E2E_REAL_RENDERER = '1'` を設定して再実行します。二台のモニター間の検査には `$env:SURTITLE_TEST_MOVE_MONITOR = '1'` を追加します。

## 有料送信の台帳

Linux CI は[台帳モデルの3設定](../.agents/skills/ai-dispatch-ledger/spec/)を TLC で検査します。Rust 実装との過去の照合点は `bda807a0eabb09b52558831cca5429705d4f85ea` です。SQLite と送信境界をローカルで検査するには次を実行します。

```powershell
cargo test -p surtitle-ai --lib --locked model_boundary_replay
cargo test -p surtitle-ai --lib --locked ledger::
```
