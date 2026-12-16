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

### 学ぶ場面の推薦と生成

`prepare` で指定する入力と実行条件の例です。準備したジョブの承認はそれぞれ独立しています。

| 用途 | 入力ファイル | モデルと実行条件 |
|---|---|---|
| 推薦・別用例の検索 | [vertex-decision.json](examples/vertex-decision.json) | `--model-id gemini-decision-2 --location global --response-mode decisions --max-output-tokens 0` |
| 訳・意味・使い方 | [vertex-scene-study.json](examples/vertex-scene-study.json) | `--model-id gemini-4-neon --location global --response-mode stream --max-output-tokens 4096 --thinking-level MEDIUM` |

推薦の入力では `card` を `null` にします。別用例の検索を試すには、同じファイルの `card` に次の値を入れます。2文のうち「延期する」の意味で使われているのは1文目です。

```json
{ "card_id": "sample", "term": "put off", "meaning": "延期する", "example": "Please don't put it off again." }
```

生成の入力では `scenes` に1〜4場面を入れます。1場面だけを選び、`focus` に `"put the trip off"` を指定すると、その部分に絞った解説を検証できます。モデルと推論設定は検証例です。
