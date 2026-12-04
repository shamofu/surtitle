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

## 配布

[Cargo.toml](Cargo.toml) のワークスペース版を更新し、`cargo update --workspace --offline` でロックファイルに反映します。[Git 操作の承認](AGENTS.md)を経て、CI を通過した main 上のコミットに同じ版の `vX.Y.Z` タグを付けて push します。公開済みの版や資産を更新する場合は新しい版を使います。[リリースワークフロー](.github/workflows/ci.yml)

Surtitle は [GPL-3.0-or-later](LICENSE) で配布します。リリースには未署名の Windows インストーラー、libmpv の対応ソース `libmpv-source.tar.gz`、`SHA256SUMS.txt` を含め、同梱物のライセンス・告知を添えます。
