# リポジトリの作業規則

## 構成と文書

- 起動・初期化・検証・公開には標準の Dev Containers や既存ツールを優先する。独自スクリプトはプロジェクト固有の必須処理に限る。
- コンテナの共有設定は Docker と wslc に対応させる。バックエンドは各自がローカルで選び、この PC に指定されたコンテナ操作手順を守る。
- バージョン・依存入力ごとに正本を一つ設ける。取得済みの上流ソースを再利用し、コピーや転送を重ねない。
- テストでは製品の動作と実際のビルド・配布要件を確認する。実装や設定の書き写し、同じ結果の二重判定を避ける。
- ファイルや処理の削除前に用途と参照元を確認し、必要な機能・設定・テスト・文書を一緒に更新する。削減数を目標にしない。
- 継続的な利用者・用途が明確な場合、または明示的な依頼がある場合のみ文書を新設する。既存文書を更新し、使い方、保守、仕様、判断理由を簡潔に書く。計画・進捗・完了報告は通常チャットまたは PR に置く。
- 日常のログ・スクリーンショット・検証報告は追跡対象外のディレクトリか CI 成果物に置く。回帰入力と期待値、必要な再現素材・対応ソース・ライセンス、明示された成果物は保持する。

## Git 操作

- コミット・タグ・プルリクエストの**作成ごとに**内容の下書きを示し、その作成に対する利用者の明示的な承認を得る。以前の承認を流用しない。コミットメッセージは Conventional Commits に従う。
- PR の close・reopen・merge は、その具体的な操作を利用者が依頼した場合に限る。実装、CI 修正、PR 作成を依頼したかの確認から、PR 操作の許可を推定しない。依頼外の過去の操作を訂正する場合も同じ。

## クレートと実行環境

- `surtitle`（`crates/desktop`）は GPUI ビュー・コントローラー・ネイティブホスト、`surtitle-core` は SQLite 学習データ・字幕解析・FSRS・可搬形式、`surtitle-tools` は実行ファイル探索・実行制限・管理更新を担当する。`surtitle-ai` は依頼・承認、Vertex/OpenAI アダプター、DPAPI、利用量、ローカル音声準備を担当する。`surtitle-ai-validation` は配布対象外の開発用 CLI とする。
- 本番 `surtitle --no-default-features` の依存関係に Electron、Tauri、WebView、ブラウザーランタイム、開発・テスト機能（`development-validation`、`e2e-fixtures`、`e2e-test`、`test-support`）を含めない。CI と `native/windows/package.ps1` で検証する。
- GPUI エンティティとネイティブウィンドウの寿命は GUI スレッドで扱う。ブロッキング・非同期処理は明示的な Tokio ランタイムで実行する。画面へ渡すのは型付き状態と認証状態のみ。保存したキー、サービスアカウント JSON、アクセストークンを渡さない。
- ウィンドウレス D3D11 `gpu-next` 再生を保ち、GPUI のピクセルと映像配置を一つの DirectComposition トランザクションで公開する。出荷版 mpv は所有権を移す専用 COM ブリッジを使う。API 2.7 候補版は Surtitle が D3D11 ターゲットを所有し、ワーカーで描画と Present を直列化し、実メディアの最初のフレーム確認後に公開する。借用の `display-swapchain` や CPU 経由のフレームコピーは禁止。公開版 GPUI Kit コアを使い、上流が同等の合成・入力・破棄テストに合格するまで `patches/gpui-pre-windows` の限定パッチを維持する。
- `ui/style.rs` の `state_label`・`state_message`・`tabular_numbers()` で日英の可変ラベル・件数の幅を確保する。単キー操作は `ui/keyboard.rs` の `page_shortcut` でページ本体のフォーカスに限定し、ボタン・スライダー・入力・メニューや IME 変換中には発動させない。`Tab`、`Escape`、`Ctrl+Enter` で `marked_text_range` を維持する。

## 保存と時刻

- `data-v1/learning.sqlite` がカード・用例・字幕・評価・可搬の表現／字幕下書きを、`data-v1/workspace.sqlite` が設定・既存カード編集・取り込みの端末内のリビジョン付き生入力を持つ。`preferences.json` は確定設定と使用中の認証 ID、`data-v1/ai-usage.sqlite` は準備した依頼・不変の承認・送信試行・プロバイダーの利用量を持つ。
- JSON・ZIP バックアップに資格情報、利用履歴、有料ジョブ、実行承認、外部ツールの選択、端末固有の運用状態を含めない。候補の追加先は学習者の明示操作で確定する。
- 本文の有効性と発話時刻は独立して扱う。時刻未確定の本文は送信音声区間と読み順を持つ `source_block`（Audio range）として保持する。近傍アンカーからの聞き直しの目安は字幕時刻と別に扱う。単語・字幕時刻を補作・補間・クランプしない。確認または手入力された時刻がなければ同期字幕と SRT・VTT の出力から外す。
- AI 遅延応答、古い読み取り、復元や出典世代をまたぐコールバックから、手編集・新しい入力リビジョンを保護する。

## AI と有料送信

- Vertex のサービスアカウント鍵と OpenAI API キーは Windows のユーザー別 DPAPI で保護する。平文保存への切り替えは禁止。コマンド引数・ログ・証跡にも秘密を含めない。
- 音声準備（FFmpeg のモノラル16 kHz PCM 抽出、固定した Silero VAD と同梱 CPU ONNX Runtime、容量制限付き FLAC 符号化）は完全オフラインで行う。外部ツールはハッシュを検証し、シェルを介さず字面どおりの引数で起動し、出力を制限する。
- 有料送信前に作品、区間、プロバイダー、モデル、最大送信回数の明示確認と不変の承認を要求する。共通 HTTP 経路で送信を直列化し、各サービスの開始済み送信と報告利用量を記録する。
- 選択されたサービス・モデルを維持し、結果不明の自動再送を禁止する。429 は AI 仕様に定めた明示承認済みの一時エラー再試行に限る。
- AI 結果を削除しても本人の下書き・抜粋は作品から開けるようにする。サービスの帰属・利用量・結果不明の記録は応答本文と独立して保持する。退役した依頼は再開・公開しない。
- 依頼の取得、送信、再試行、間隔、計上、プロバイダー分離を変えたら `crates/ai/src/vertex/fault_tests/model_boundary_replay.rs` と台帳・プロバイダー分離テストも更新する。

## 依存入力、出力と検証

- アプリ版は `Cargo.toml` の `[workspace.package].version`、Rust は `rust-toolchain.toml` と `[workspace.package].rust-version`、ネイティブ DLL・Silero・VC Runtime は `native/runtime-windows-x64.json` と `native/build/sources.json`、ライセンス許可は `deny.toml` と `about.toml` を正本とする。
- `.cargo/config.toml` に沿ってビルド、準備済み資源、成果物、テスト結果を追跡対象外の `work/target`、`work/resources`、`work/artifacts`、`work/test-results` に置く。
- `default-members` は `crates/core`、`crates/tools`、`crates/ai` のみ。デスクトップと検証 CLI は `--workspace` または `-p` で指定する。`patches/gpui-pre-windows` は `workspace.exclude` にある。Windows では `cargo test -p gpui-pre-windows --lib --locked` も明示実行する。
- 通常の単体・統合テストはオフライン、有料送信ゼロで行う。開発・検証 CLI・フィクスチャの保存先に通常の `%LOCALAPPDATA%\app.surtitle.desktop` を指定しない。
- `cfg(windows)`・`cfg(unix)` を含む環境依存コード変更時は Windows と Linux Dev Container の両方でコンパイル・テスト・Clippy を確認し、ローカルで未実行のプラットフォームや CI を明記する。
- Linux・GPUI テストプラットフォーム・ガードの検査だけで、実機の D3D11／DirectComposition、日本語 IME、音声出力、複数 DPI／モニター間移動、GPU 性能を確認したと報告しない。

## 仕様の正本

| 対象 | 文書 |
| --- | --- |
| 学習用語と関係 | [用語集](GLOSSARY.md) |
| 利用者が観察できる動作・画面別受け入れ例 | [製品仕様](docs/product-spec.md) |
| 概要・開発コマンド・リリース | [README](README.md) |
| クレート・保存先・GPUI 描画と動作契約 | [設計](docs/architecture.md) |
| AI サービス・範囲・承認・音声準備・再試行・復旧 | [AI](docs/ai.md) |
| Vertex CLI のセットアップと送信を制限した評価 | [Vertex 検証](docs/vertex-verification.md) |
| 学習バックアップ・出力・復元 | [データ入出力](docs/data-transfer.md) |
| 外部・管理版 CLI の探索、実行、更新 | [ツール](docs/tools.md) |
| 通常検査とネイティブ統合テスト | [検証](docs/testing.md) |
| libmpv・ORT の準備、前提条件、NSIS 配布 | [ネイティブビルド](docs/native-runtime.md) |
| Linux 開発環境とボリューム分離 | [Dev Container](.devcontainer/README.md) |
