# Surtitle

動画・音声で出会った表現を、その場面の音声と一緒に復習できる Windows 11 x64 向けの学習アプリです。

## 起動

Visual Studio C++ Build Tools、[指定版の Rust](rust-toolchain.toml)、PowerShell 7、7-Zip を用意します。[ネイティブビルドの手順](docs/native-runtime.md)に従って `work/native-ci-artifact` を準備し、リポジトリ直下で実行します。

```powershell
pwsh -File native/windows/native-prepare.ps1
pwsh -File native/windows/native-smoke.ps1
cargo run --locked --package surtitle
```

[Linux 開発コンテナー](.devcontainer/README.md)・[テストと Windows 実機検証](docs/testing.md)・[Vertex 検証 CLI](docs/vertex-verification.md)

## 字幕から学ぶ

1. 字幕や表現を直接選び、**この場面を学ぶ**（M）を開きます。おすすめから選ぶ場合は、**学ぶ場面** で Decision 2 の送信内容を確認します。自分のレベルに合う候補が最大4件表示され、原文と音声を確認できます。習熟度を変えても保存済みの判定を使えます。
2. 学びたい場面を最大4件選び、生成を承認します。場面の訳、表現、意味、使い方が一度に届きます。表現を指定したときは解説用、ほかは語彙用のモデルを使います。場面の訳は元字幕に反映されません。全文や選択範囲の翻訳はツールから行えます。
3. 残したい内容を学習ノートの候補に保存し、原文と音声付きのカードにします。カードの詳細で **別の用例を探す** を選ぶと、同じ学習言語の教材で同じ意味の用例を探せます。再生して確認した用例だけを追加します。復習ではその用例の訳があれば表示します。

推薦、学習内容の生成、別用例の検索は、それぞれ送信前に承認が必要です。Decision 2 の対応先は `global`、`us`、`eu` です。利用できない地域でも、字幕を直接選んで学べます。

## 配布

[Cargo.toml](Cargo.toml) のワークスペース版を更新し、`cargo update --workspace --offline` でロックファイルに反映します。[Git 操作の承認](AGENTS.md)を経て、CI を通過した main 上のコミットに同じ版の `vX.Y.Z` タグを付けて push します。公開済みの版や資産を更新する場合は新しい版を使います。[リリースワークフロー](.github/workflows/ci.yml)

Surtitle は [GPL-3.0-or-later](LICENSE) で配布します。リリースには未署名の Windows インストーラー、libmpv の対応ソース `libmpv-source.tar.gz`、`SHA256SUMS.txt` を含め、同梱物のライセンス・告知を添えます。
