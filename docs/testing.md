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

Windows ではワークスペースから除外されているバックエンドも `cargo test -p gpui-pre-windows --lib --locked` で検証します。

## Windows 実機

対話可能なデスクトップで `SURTITLE_TEST_FFMPEG` に FFmpeg の絶対パスを指定し、同じディレクトリに ffprobe を置きます。日本語 IME を検査する場合は UI テストに `-JapaneseIme` を追加します。ピクセル測定には対象ウィンドウ全体が一つのモニターに映る状態が必要です。

```powershell
pwsh -File native/windows/native-prepare.ps1 -WithDevModel
pwsh -NoProfile -File native/windows/ui-e2e.ps1 -Affected -ListOnly
pwsh -NoProfile -STA -File native/windows/ui-e2e.ps1 -Affected
```

`-Affected` は既定で `HEAD` と作業ツリーを比較します。ステージ済み・未ステージ・未追跡のファイルが対象です。ブランチ全体を確認する場合は `-BaseRef origin/main` を追加します。`-ListOnly` はビルド前に必要な準備と実行順を表示します。`-Verbose` を加えると、各ファイルがどのシナリオを選んだか確認できます。

| 確認したい変更 | 実行の指定 |
|---|---|
| タイトルバーのタブ・処理状況・テーマ切替 | `-Scenario caption`。840pxと広幅で4タブを操作し、処理状況とテーマ切替のボタンを確認します。 |
| 設定の修正 | `-Scenario 40-settings`。空のライブラリで設定を変更し、再起動後の値も検査します。複数指定は `-Scenario 40-settings,caption` です。 |
| 映像とダイアログの重なり | `-Scenario compositor`。DirectComposition と子ウィンドウで開閉前後を撮影します。 |
| 統合確認 | 引数を省略して全シナリオを実行します。 |

Windows CI は PR で差分に対応するシナリオを実行し、共通 UI・依存関係・分類できない変更は全件を実行します。`main`・リリースタグ・手動実行も全件が対象です。結果と所要秒数は `work/test-results/ui-e2e/<実行ID>/scenarios.json` に保存します。

個別操作の前提条件は `pwsh -NoProfile -STA -File .agents/skills/verify/scripts/surtitle-verify.ps1 doctor` で検査します。[Windows CI](../.github/workflows/ci.yml) の native_host のビルド・テストと同じ手順で、`SURTITLE_NATIVE_HOST` にサンプルの絶対パス、`SURTITLE_RESOURCE_DIR` に準備した資源を指定します。実機の描画検証には `SURTITLE_E2E_REAL_RENDERER=1`、二台のモニター間の検査には `SURTITLE_TEST_MOVE_MONITOR=1` を追加します。

## 有料送信の台帳

Linux CI は[台帳モデルの4設定](../.agents/skills/ai-dispatch-ledger/spec/)を TLC で検査します。Rust 実装との過去の照合点は `bda807a0eabb09b52558831cca5429705d4f85ea` です。SQLite と送信境界をローカルで検査するには次を実行します。

```powershell
cargo test -p surtitle-ai --lib --locked model_boundary_replay
cargo test -p surtitle-ai --lib --locked ledger::
```
