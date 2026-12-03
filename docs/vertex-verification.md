<a id="verify-vertex-ai-with-your-credentials"></a>

# 自分の認証情報で Vertex AI を検証する

Windows 11 x64 で実施する。アプリと開発用 CLI は送信の承認・利用量の記録規則を共有する。ローカル準備は生成依頼を送らず、実行には明示的な承認が必要。CLI は製品に同梱せず、通常プロファイルとは別の検証ディレクトリを使う。[AI の仕様](ai.md)

<a id="google-cloud-setup"></a>

## Google Cloud の準備

課金を有効にしたテスト用プロジェクトで Vertex AI API を有効にする。サービスアカウントにはモデルのプロジェクトで Vertex AI User など、用途に応じた権限を付ける。組織の制限、選んだモデルとロケーションの利用可否も確認する。[Google の開始手順](https://docs.cloud.google.com/gemini-enterprise-agent-platform/models/start)・[アクセス制御](https://docs.cloud.google.com/gemini-enterprise-agent-platform/models/access-control)

JSON キーはリポジトリ、コンテナ、チャット、公開 CI の外に保管する。アプリのファイル選択または CLI にキーのパスを渡すと、Rust が Windows DPAPI で保護したコピーを保存する。画面にキーの内容は渡さない。[Google のキー管理手順](https://docs.cloud.google.com/iam/docs/keys-create-delete)

<a id="application-workflow"></a>

## アプリで試す

インストール済みのアプリ、または開発ビルドを起動する。「設定」でキーをインポートし、プロジェクト・ロケーション・正確なモデル ID と生成設定を確認する。最初の承認には短い素材を使う。[ネイティブ実行環境](native-runtime.md)

準備、承認、字幕の段階的な反映、報告された利用量と 429 の再試行条件は AI の仕様に従う。保存済みの文字起こしの訂正や抜粋から用例を保存する操作は、追加のプロバイダー送信なしで試せる。[AI の仕様](ai.md)・[保存応答の再解析](ai.md#saved-responses-and-local-recovery)・[保存した抜粋](ai.md#earlier-draft-bookmarks)

以下の CLI は一ジョブにつき一依頼を送る。アプリの文字起こしで承認できる HTTP 429 の自動再試行は使わない。出力形式と精算を検証した後、生成文の品質は元の素材と照合して判断する。

<a id="build-and-initialize-the-cli"></a>

## CLI をビルドして初期化する

リポジトリのルートで実行する。通常のアプリデータを指定せず、検証用に新しいディレクトリを選ぶ。

```powershell
cargo build -p surtitle-ai-validation --locked
$validator = Join-Path (Get-Location) 'work\target\debug\surtitle-ai-validation.exe'
$validationRoot = Join-Path (Get-Location) 'work\vertex-validation-v1'
New-Item -ItemType Directory -Path (Split-Path $validationRoot) -Force | Out-Null
& $validator init --data-root $validationRoot
& $validator import-key --data-root $validationRoot --key-file 'C:\Keys\surtitle-validation.json'
$credentialId = 'COPY_THE_RETURNED_CREDENTIAL_ID'
& $validator check-key --data-root $validationRoot --credential-id $credentialId
```

バージョン 1 の検証ストアを新規初期化すると、検証用マーカーと AI 履歴がこのディレクトリに入る。モデル一覧の取得では OAuth 認証とメタデータ照会の通信を行う。

```powershell
& $validator list-models --data-root $validationRoot --credential-id $credentialId --location global
```

<a id="prepare-one-text-request"></a>

## テキスト依頼を一件準備する

準備には正確なモデル ID、ロケーション、出力上限が必要。下のモデル ID を置き換え、そのモデルが対応する思考設定を指定する。解説・翻訳を試すときは対応するサンプルのタスク JSON を使い、ケース ID も変える。

```powershell
& $validator prepare --data-root $validationRoot --credential-id $credentialId `
  --case-id quick-vocabulary --task-file (Join-Path (Get-Location) 'docs\examples\vertex-vocabulary.json') `
  --model-id EXPLICIT_MODEL_ID --location global --max-output-tokens 4096 --thinking-level LOW
```

出力 JSON の `requestScope` で準備済みジョブの `id` と `digest`、承認期限の `expiresAtMs` を確認する。出典、モデル設定、送信回数、音声を含む場合は実際に送る長さを見てから実行する。

<a id="approve-and-run"></a>

## 承認して実行する

準備した内容を確認してから、ジョブ ID とダイジェストをコピーする。

```powershell
$jobId = 'REVIEWED_JOB_ID'
$digest = 'REVIEWED_DIGEST'
& $validator show --data-root $validationRoot --job-id $jobId
& $validator run --data-root $validationRoot --job-id $jobId --digest $digest `
  --acknowledge-unqualified --approve-send
```

`run` には、生成結果には確認が必要であることの了承と、送信への同意の両方が必要。検証ジョブは一回送信し、制限付きの根拠を保存する。内容の検証に失敗しても有効な利用報告は記録する。完全で有効な応答に利用量が含まれない場合は、`usageState` を `unreported` として保存する。タイムアウトや切断は結果不明となる。

再試行する場合、結果不明の試行があればその記録を特定して確認済みにする。送信範囲を更新し、内容を再確認した後に再試行フラグを付けて明示的に実行する。確認操作だけでは再送しない。

```powershell
& $validator acknowledge-unknown --data-root $validationRoot --attempt-id 'REVIEWED_ATTEMPT_ID'
& $validator refresh-scope --data-root $validationRoot --job-id $jobId
```

標準の検証上限はデータディレクトリごとに最大 120 試行、音声は累計 90 分。別の検証キャンペーンでは、`label`、`jobIds`、`expiresAtMs` を含む JSON を作り、`campaign-prepare --data-root ABS_DIR --jobs-file ABS_JSON` を実行する。返された `campaign` と `approvalTemplate` を確認し、確認したテンプレートを `campaign-approve` に `--approval-file` と `--campaign-id` で渡す。個別の送信にはジョブのダイジェスト、キャンペーン ID とそのダイジェストを指定した `run` が必要。回数・音声の上限は再起動後も保持する。

<a id="prepare-a-short-audio-request"></a>

## 短い音声を一件準備する

プロバイダーへ送る許可がある素材を選び、聞き取りやすい発話を 10〜15 秒用意する。CLI はモノラル 16 kHz PCM16 の WAV 全体を実測する。上限は 1〜240 秒の範囲で明示する。

```powershell
ffmpeg -nostdin -hide_banner -n -ss 0 -i 'C:\Media\owned-speech.mp4' `
  -t 15 -vn -ar 16000 -ac 1 -c:a pcm_s16le (Join-Path $validationRoot 'speech-15s.wav')
& $validator prepare --data-root $validationRoot --credential-id $credentialId `
  --case-id speech-en-01 --audio-file (Join-Path $validationRoot 'speech-15s.wav') `
  --adapter transcribe --language en --max-audio-seconds 15 `
  --model-id EXPLICIT_TRANSCRIBE_MODEL_ID --location global --max-output-tokens 4096
```

仮のモデル ID を置き換え、音声、ハッシュ、ロケーション、実測時間、出力上限を確認してから承認する。各ジョブの依頼は一件。失敗時も選択したモデルを維持する。

<a id="preserve-and-inspect-evidence"></a>

## 検証記録を保存して確認する

```powershell
& $validator report --data-root $validationRoot --output (Join-Path $validationRoot 'report-001.json')
```

レポートは既存ファイルの上書きを拒否するため、新しい名前を指定する。報告済み利用量、試行結果、時刻、解析済み出力、サイズ制限付きの生成本文（思考部分を除く）と単語時刻を収録する。認証情報、トークン、思考本文、プロバイダーの任意の診断は収録しない。生成文に送信した素材が含まれる場合があるので、共有前に内容を確認する。

字幕の再生とエクスポートにはアプリを使う。オフラインの `review-audio` は準備済み WAV と保存したレポートを検証し、アプリと同じ処理で時刻を音声上の位置に戻し、区間を結合する。データディレクトリ、キー、ネットワークは不要。

```powershell
& $validator review-audio --review-manifest 'C:\Evaluation\review-manifest.json' `
  --results 'C:\Evaluation\report.json' --output 'C:\Evaluation\stitched-review.json'
```

オフラインの回帰テストとネイティブ統合テストではアプリの挙動を検証する。生成文と時刻の正確さは元音声を聞いて確認する。[テスト手順](testing.md)

<a id="troubleshooting"></a>

## 問題を切り分ける

| 症状 | 確認すること |
| --- | --- |
| キーを取り込めない・復号できない | JSON 形式、ファイルの存在、暗号化した本人の Windows アカウント。平文での代替保存は行わない。 |
| 認証失敗・401 | キーとサービスアカウントの状態、システム時計。 |
| 403 | 対象 API、課金、プロジェクト権限、組織の制限。メタデータ照会と生成の権限は異なる場合がある。 |
| 404・モデル非対応 | 正確なモデル ID、ロケーション、プロジェクトでの利用可否、プレビュー提供条件。 |
| 思考設定・アダプター非対応 | 指定した設定がモデルの契約に合うか確認し、新しく準備して内容を見直す。 |
| 文字起こし中の 429 | アプリでは待ち時間と再試行回数を確認する。回数を使い切った場合やサーバー指定の待ちが 5 分を超える場合は残作業を見直す。以前の結果不明を確認してから新たに承認する。 |
| その他のサーバーエラー・切断 | 送信を止めて試行履歴を読み、再試行する場合は別途承認する。 |
| 単語時刻が不正 | 保持された「音声範囲」の本文を使う。同期表示には有効な発話時刻を必要とし、再依頼は別途承認する。 |
| 応答が破損・不完全 | 保存した根拠と元音声を確認する。利用量を精算できた応答でも内容の検証は別に必要。 |
