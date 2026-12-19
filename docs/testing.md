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

対話可能なデスクトップで `SURTITLE_TEST_FFMPEG` に FFmpeg の絶対パスを指定し、同じディレクトリに ffprobe を置きます。ピクセル測定時はウィンドウ全体を1台のモニターに収めます。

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

`-Affected` は `HEAD` 以降の変更（未追跡を含む）からシナリオを選びます。ブランチ全体は `-BaseRef origin/main`、準備と実行順の確認は `-ListOnly`、選択理由の表示は `-Verbose` を追加します。

個別に実行する場合は `-Affected` を次の指定に置き換えます。

| 確認したい変更 | 実行の指定 |
|---|---|
| カード編集中の日本語入力と取り消し | 日本語 IME を導入した環境で `-Scenario 50-management -JapaneseIme` |
| 場面推薦と学習 | `-Scenario 15-text-ai`。外部送信のない模擬 AI で翻訳から学習ノートへの保存までを試し、承認前後の送信回数を確認します。`python` で Python 3 を起動できる環境が必要です。 |
| タイトルバーの通知・ドラッグ | `-Scenario caption`。ボタン操作とドラッグを[複数の幅](../native/windows/ui-e2e/plan.ps1)で検査します。画面の有効幅は1000論理ピクセル以上必要です。 |
| 字幕の切替と通知履歴 | `-Scenario 20-media`。840×443pxで字幕切替の結果と「閉じる」の位置を確認し、ダイアログを閉じてから履歴を開きます。 |
| 設定の変更と再起動 | `-Scenario 40-settings`。単独または `-Scenario 40-settings,caption` なら空のライブラリ、全件実行時は登録済みの教材を使います。 |
| 映像とダイアログ・通知履歴の重なり | `-Scenario compositor`。動的テクスチャと子ウィンドウで開閉前後を撮影し、映像の復帰とクリックの届く範囲を確認します。 |
| 統合確認 | 引数を省略して全シナリオを実行します。 |

タイトルバーの通知は表示から5秒でベルに戻ります。表示時間と連続通知による延長はGPUIのテスト用時計で検証します。Windows E2Eでは通知が消えるのを待たずに操作し、通知の内容は履歴で確認します。

Windows CI は PR で差分に対応するシナリオを実行し、共通 UI・依存関係・分類できない変更は全件を実行します。`main`・リリースタグ・手動実行も全件が対象です。結果と所要秒数は `work/test-results/ui-e2e/<実行ID>/scenarios.json` に保存します。

個別操作の前提条件は `pwsh -NoProfile -STA -File .agents/skills/verify/scripts/surtitle-verify.ps1 doctor` で検査します。映像の位置検査では、意図的にずらした目印を検出した後、6か所以上で計24フレーム以上を測ります。すべてのフレームで映像と UI の中心のずれが1物理ピクセル以内なら合格です。

`composition_tests` と `native_host_pixels` は既定で WARP を使います。実機 GPU を必須にするには `$env:SURTITLE_E2E_REAL_RENDERER = '1'` を設定して再実行します。モニター間の移動は `$env:SURTITLE_TEST_MOVE_MONITOR = '1'` で `native_host_pixels` を実行します。

## 形式検証

リポジトリのルートから変更に関係するコマンドを実行します。各コマンドは TLA+ のモデルを TLC で検査し、同じ場面を Rust のテストで再現します。実際の有料 API や利用者のデータは使いません。

| 確かめること | 実行コマンド |
|---|---|
| [有料送信の台帳](../.agents/skills/ai-dispatch-ledger/SKILL.md)で結果不明の間は別の予約も止まる | `python verification/check.py ai-dispatch-ledger` |
| [文字起こし結果の削除](../.agents/skills/transcript-retirement/SKILL.md)を中断しても手入力の字幕とその後の編集が残る | `python verification/check.py transcript-retirement` |

Rust のビルド環境と Python 3 に加え、Java（Linux CI は 21）と [TLA+ tools v1.7.4](https://github.com/tlaplus/tlaplus/releases/download/v1.7.4/tla2tools.jar) を使います。`TLA2TOOLS` に保存した JAR のパスを指定し、`java` を PATH に追加するか `JAVA` に実行ファイルの絶対パスを指定します。未指定なら mise にインストール済みの `http:tla2tools@1.7.4` と `java` も探します。`python3` が Python 3 のコマンド名なら読み替えてください。

Linux CI は `python3 verification/check.py models` で JAR の SHA-256 を照合し、台帳の3設定と字幕の1設定を検査します。Rust 側はワークスペース全体の `--all-features` テストに含まれます。直後に `python3 verification/check.py ci-results` が nextest の JUnit レポートを読み、必須テストの欠落やスキップを検出します。

検査の範囲、対応する関数、最後に照合したコミットは各スキルに記載しています。結果を図や反例の手順で読むには、検査後に pstack の `/statechart` を使います。Windows のサンドボックスで mise の導入先が見えない場合は、同じ `TLA2TOOLS` と `JAVA` を明示してください。
