---
name: verify
description: "Surtitle の Windows デスクトップを実際に操作し、画面と保存結果を検証する。開発中に教材、再生・字幕、模擬 AI、学習ノート、設定・データ移行の動作確認が必要なときや、Windows UI E2E を依頼されたときに使う。"
---

# Surtitle の実機検証

[機能別の索引](features/README.md)から、変更に関係する操作を選ぶ。開発中も必要に応じて自動実行できる。検証用のウィンドウが前面に出てマウスも動くことを事前に短く伝える。同じ Windows デスクトップで複数の UI テストを同時に動かさない。利用者の Surtitle、教材、資格情報には触れない。

## Launch

リポジトリ直下、対話可能な Windows 11 x64、PowerShell 7 の STA で実行する。Python 3 の `python` と、同じフォルダーにある `ffmpeg.exe` と `ffprobe.exe` が必要。PATH で見つからない場合は `SURTITLE_TEST_FFMPEG` に FFmpeg の絶対パスを指定する。DLL や Silero モデルがない場合は[ネイティブ環境の準備](../../../docs/native-runtime.md)に従い、`pwsh -File native/windows/native-prepare.ps1 -WithDevModel` を実行する。

**場面の推薦から候補保存まで**は次の 1 コマンドで検証する。ビルド、診断、動画と字幕の登録、模擬 AI の操作、記録、終了を含む。

```powershell
pwsh -NoProfile -STA -File .agents/skills/verify/scripts/verify-scene-study.ps1
```

**個別操作**では次の例を 1 つの `pwsh -NoProfile -STA` セッションで実行する。通常ビルドは検証用データの指定を無視するので、起動直前に `e2e-test` でビルドする。検証中に別のビルドで実行ファイルを上書きしない。

```powershell
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$v = '.agents/skills/verify/scripts/surtitle-verify.ps1'
cargo build --locked -p surtitle --features e2e-test
python -c 'import sqlite3'
$check = & $v doctor | ConvertFrom-Json
if (!$check.healthy) { throw ($check.issues -join ' ') }
$id = [guid]::NewGuid().ToString('N')
$s = "work/verify/$id/session.json"
try {
    $run = & $v launch -RunId $id -GenerateVideo -AiScenario success | ConvertFrom-Json
    $live = & $v doctor -Session $s | ConvertFrom-Json
    if (!$live.healthy -or !$live.session.navLibraryEnabled) { throw 'Surtitle not ready' }
    & $v snapshot -Session $s -Name before
    & $v db -Session $s -Out before
    & $v click -Session $s -Id nav-settings
    & $v click -Session $s -Id settings-tab-appearance
    & $v wait -Session $s -Id settings-tab-appearance -Name Appearance
    & $v snapshot -Session $s -Name after
    & $v db -Session $s -Out after
} finally {
    if (Test-Path -LiteralPath $s) { & $v cleanup -Session $s }
}
Get-ChildItem -LiteralPath "work/test-results/verify/$id"
```

この例の設定画面を開く部分を、機能別の操作に置き換える。`-GenerateVideo` はテスト動画を作るだけで、ライブラリは空から始まる。登録済み教材と復習カードが必要なら代わりに `-SeedFixture` を使う。別シェルから操作する場合は `launch` に `-Hold` を付け、出力された `sessionFile` を `-Session` に渡す。

## Doctor

起動前は `pwsh -NoProfile -STA -File .agents/skills/verify/scripts/surtitle-verify.ps1 doctor`、起動直後と異常時は `& $v doctor -Session $s` で読み取り専用の診断を行う。`healthy` はビルド種別を保証しない。今回の PID と実行ファイル、応答、`navLibraryEnabled`、`profileDir` が今回の `work/verify/$id/profile` であることを照合する。対象を特定できなければ入力を止める。

## Drive

- 実際の UI を `wait`、`click`、`wait-gone` で操作する。`-Id` を優先し、必要なら `-Name` と `-Type` を組み合わせる。ファイル選択は `file-dialog`、入力は `set-text`、ショートカットは `keys` を使う。
- AI の承認前に `db` の `preferences.mockProfile`、画面の `ai-mock-notice` と送信先のモデルを確認する。どれかが不一致なら中止する。実際の Vertex AI や課金を伴う検証 CLI は使わない。
- 回帰テストは索引の `-Scenario` を選ぶ。`-Affected -ListOnly` で実行範囲を確認できる。分類外の変更はスキルの編集だけでも全件になる。

## Evidence

操作ごとに入口、入力、前後の `snapshot`（PNG と `.uia.txt`）を対応付ける。保存直後の値は `db -Out` の JSON、書き出しは出力ファイルの中身で確かめる。次回起動時の保持を検証するときは、同じプロファイルで再起動する回帰テストを選ぶ。テスト用の直接書き込みで結果を作らない。個別操作の標準出力は必要に応じて `$run.evidenceDir` に保存する。

実行した入口、実測値、記録先、未確認の項目と理由を日本語で報告する。標準の E2E 再生は消音で、通常の GPU 描画は保証しない。映像と UI の重なりは [`compositor`](../../../docs/testing.md) で確認する。

## Cleanup

失敗時も `finally` で今回の `session.json` に対してだけ `cleanup` を呼ぶ。プロセス名で一括終了しない。起動に失敗してセッションがないときは、今回の PID・実行ファイル・一時ディレクトリを特定してから処理する。

実行後に専用プロセスと `work/verify/$id` が消え、`work/test-results/verify/$id/` 内の記録が読めることを確かめる。別の [Windows E2E](../../../native/windows/ui-e2e.ps1) は `work/test-results/ui-e2e/` に結果を残す。`work/ui-e2e/` の一時データは今回の実行 ID と照合してから片付ける。

## Helpers

- [surtitle-verify.ps1](scripts/surtitle-verify.ps1) は個別のセッションを管理し、[Windows UI Automation](../../../native/windows/ui-e2e/driver.ps1) を使って操作する。
- [verify-scene-study.ps1](scripts/verify-scene-study.ps1) は[場面学習](features/scene-study.md)の承認、模擬送信、候補の内容を同じ実行で照合する。
