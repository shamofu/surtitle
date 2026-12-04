# Windows の Vertex 検証 CLI

課金を有効にした検証用プロジェクトで Vertex AI API を有効にし、サービスアカウントに対象モデルを呼び出す権限を付けます。JSON キーはリポジトリと公開 CI の外に保管します。[Google のキー管理手順](https://docs.cloud.google.com/iam/docs/keys-create-delete)

リポジトリ直下から検証専用の新しいデータディレクトリを初期化します。各コマンドと承認フラグは CLI のヘルプにあります。

```powershell
cargo build -p surtitle-ai-validation --locked
$validator = Join-Path (Get-Location) 'work\target\debug\surtitle-ai-validation.exe'
$validationRoot = Join-Path (Get-Location) 'work\vertex-validation-v1'
New-Item -ItemType Directory -Path (Split-Path $validationRoot) -Force | Out-Null
& $validator init --data-root $validationRoot
& $validator --help
```

[語彙](examples/vertex-vocabulary.json)・[解説](examples/vertex-explanation.json)・[翻訳](examples/vertex-translation.json)の入力例を使えます。有料送信は `show` で出典・範囲・モデル・最大送信回数を確かめ、確認した ID とダイジェストで明示的に承認します。
