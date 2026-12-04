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
pwsh -NoProfile -STA -File native/windows/ui-e2e.ps1
```

個別操作の前提条件は `pwsh -NoProfile -STA -File .agents/skills/verify/scripts/surtitle-verify.ps1 doctor` で検査します。[Windows CI](../.github/workflows/ci.yml) の native_host のビルド・テストと同じ手順で、`SURTITLE_NATIVE_HOST` にサンプルの絶対パス、`SURTITLE_RESOURCE_DIR` に準備した資源を指定します。実機の描画検証には `SURTITLE_E2E_REAL_RENDERER=1`、二台のモニター間の検査には `SURTITLE_TEST_MOVE_MONITOR=1` を追加します。

## 有料送信の台帳

Linux CI は[台帳モデルの4設定](../.agents/skills/ai-dispatch-ledger/spec/)を TLC で検査します。Rust 実装との過去の照合点は `bda807a0eabb09b52558831cca5429705d4f85ea` です。SQLite と送信境界をローカルで検査するには次を実行します。

```powershell
cargo test -p surtitle-ai --lib --locked model_boundary_replay
cargo test -p surtitle-ai --lib --locked ledger::
```
