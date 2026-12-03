# AI 応答のテストデータ

`structured-responses.json` は Surtitle のテスト用に作成した架空の応答（GPL-3.0-or-later）です。実サービスの応答、認証情報、トークン、外部メディアを含みません。

`models::fixture_tests` は有効・無効の両方の応答を製品のパーサーに通します。ワーカーと台帳のテストは、認証、通信、利用量、予約、取消、復旧、再適用の失敗をネットワークや鍵を使わず検証します。

`cargo test -p surtitle-ai --locked` で実行します。実モデルの意味理解の精度を調べるには別途評価が必要です。[回帰・評価用のデータ](evaluation/README.md)
