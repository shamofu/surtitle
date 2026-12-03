# Surtitle

Surtitle は動画・音声で出会った表現を、その場面の音声と一緒に復習できる Windows 11 x64 向けの学習アプリです。Rust、GPUI Kit、SQLite を使用し、日本語・英語表示とライト・ダークテーマに対応します。

## 作品から復習まで

1. 動画または音声を登録します。一本を開くと一時停止で始まります。「教材の管理」から SRT・WebVTT や埋め込みのテキスト字幕を取り込めます。字幕のインライン装飾は取り込み時に整理されます。
2. 学習画面で気になった字幕または語句を選び、「候補に保存」を押します。同じ選択を再び保存しても、それまでの編集を保持します。
3. 学習ノートで場面を聞き直し、**新しいカードにする**を選びます。すでに覚えている語義に場面を加えるときは、**既存カードに用例を追加**から見出しや意味を検索し、自分で一枚を選びます。後から用例だけを別のカードへ移せます。
4. 復習では場面の音声を聞いて意味を思い出し、答えを開いて自己評価します。音声が使えないときは見出しと原文で出題します。同じカードの用例は FSRS の予定を共有し、作品別の復習にも使えます。[学習用語](GLOSSARY.md)・[画面別の仕様と受け入れ例](docs/product-spec.md)

学習画面では動画上のホイールで ±5 秒、音量表示上では ±5 ポイントずつ調整できます。ページ本体にフォーカスがあるときのキー操作は次のとおりです。

| 画面 | キー |
| --- | --- |
| 学習 | `Space` 再生・停止、`←` `→` 5秒移動、`R` 現在の字幕を再生、`P` `N` 前後の字幕、`L` リピート、`T` 訳、`M` 意味、`S` 候補を保存、`B` 学習ノート、`[` `]` 速度を0.05倍ずつ調整、`F` 全画面、`Esc` 全画面解除・ページへフォーカスを戻す |
| 復習 | `Space` 答えを開く、`1`〜`4` 評価、`R` 聞き直す、`E` カードを編集、`Z` 直前の評価を取り消す |

文字起こし用の音声準備は端末内で行います。任意の Vertex AI・OpenAI 機能を使う場合は、自分の認証情報を登録し、対象の作品・範囲・サービス・モデル・最大送信回数を確認して承認します。再生には同梱の libmpv、抽出・変換には選択した FFmpeg と ffprobe を使用します。[AI の利用](docs/ai.md)・[ツールの選択](docs/tools.md)

通常の学習データの保存先は `%LOCALAPPDATA%\app.surtitle.desktop` です。ライブラリから作品を除外しても元ファイルと保存済みカードは保持されます。別の端末へ音声ごと移す場合は ZIP バックアップを使用します。[データの入出力](docs/data-transfer.md)

## 開発と検証

Windows では Visual Studio C++ Build Tools、指定版の Rust、PowerShell 7、7-Zip を用意します。`work/native-ci-artifact` にネイティブビルドの成果物を準備し、リポジトリ直下で以下を実行します。[Rust ツールチェーン](rust-toolchain.toml)・[ネイティブビルド手順](docs/native-runtime.md)

```powershell
pwsh -File native/windows/native-prepare.ps1
pwsh -File native/windows/native-smoke.ps1
cargo run --locked --package surtitle
```

| 目的 | コマンド |
| --- | --- |
| デスクトップをビルド | `cargo build --locked --package surtitle` |
| 全クレートのテスト | `cargo nextest run --workspace --all-features --locked --profile ci` |
| 開発機能を外した AI テスト | `cargo nextest run -p surtitle-ai --no-default-features --locked --profile ci-no-default` |
| 静的検査 | `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` |
| 書式・ライセンス | `cargo fmt --all -- --check`、`cargo deny check licenses bans sources` |
| Windows インストーラーを作成 | `pwsh -File native/windows/package.ps1` |

出力は `work/target`、ネイティブ資源は `work/resources` に置きます。開発時は隔離プロファイルを使用します。[検証と実機テスト](docs/testing.md)・[Linux Dev Container](.devcontainer/README.md)・[設計とデータの責務](docs/architecture.md)・[Vertex 検証 CLI](docs/vertex-verification.md)・[リポジトリの作業規則](AGENTS.md)

## CI とリリース

`main` への push と PR、`v*` タグで **Test and release** が走ります。Linux とネイティブ依存のビルドを並列実行し、DLL と対応ソースの準備後に Windows で Rust・ネイティブ統合・UI の順に検証します。パッケージ作成は別の release ビルドを使います。集約チェック `ci` は四つのジョブすべての成功を要求します。

1. `Cargo.toml` の `[workspace.package].version` を安定版番号に設定し、`cargo update --workspace --offline` でロックファイルに反映します。
2. リポジトリの個別承認規則に従って変更を `main` に取り込みます。CI を通過したコミットに、版と一致する `vX.Y.Z` タグを付けて push します。
3. タグのワークフローが `main` 履歴・リモートタグと検証済みコミットの一致を確認し、同じ実行の成果物から公開します。一時的な障害は同じ実行を再試行します。未完成の下書きリリースが残った場合はその下書きだけを削除します。コード修正やタグの対象の訂正には新しい版・タグを使います。

GitHub CLI がリリースノートを生成します。公開物は未署名の Windows インストーラー、`libmpv-source.tar.gz`、`SHA256SUMS.txt` です。公開済みの版・資産は置き換えません。Surtitle は GPL-3.0-or-later で配布します。同梱物には各コンポーネントのライセンスと必要な告知、libmpv の対応ソースを添えます。
