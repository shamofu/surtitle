<a id="application-test-guide"></a>

# アプリケーションのテストガイド

通常の検証では作成済みのフィクスチャと使い捨てのデータを使い、有料サービスへの送信は行わない。

| テストの層 | 確認する内容 |
| --- | --- |
| 単体・ストア（`surtitle-core`、`surtitle-tools`） | 字幕解析と `clean_cue_text` による装飾除去、文のグループ化、用例と FSRS の復習予定・間隔プレビュー・評価取り消し、バックアップ検証とサイズ制限、外部プロセスの入出力・時間制限。 |
| オフライン AI と障害の再現（`surtitle-ai`、`surtitle`） | 実際の SQLite とオフライン HTTP を使い、承認、実行権の取得、送信、使用量の記録、精算、字幕の公開を検証する。 |
| GPUI テストプラットフォーム（`surtitle`） | `ui/tests/` が実際のビューとサービスを操作し、日本語・英語のレイアウト、ホイール、アニメーション、学習・復習のショートカット、IME の未確定範囲、音声プレビュー、復習の取り消し・絞り込み・自動再生を検証する。 |
| 実メディア・ネイティブ DLL（`#[ignore]`） | FFmpeg・ffprobe の抽出と分割、360 秒・900 秒の実メディアによる FLAC エンコード、Windows の libmpv、Silero ORT、D3D11 合成、非表示 HWND の `study_wheel::applied` を、前提がそろった環境で明示的に実行する。 |

AI のテスト範囲には、OpenAI のファイル上限 25,000,000 バイト・24 時間、Vertex の 15 分・30,240 秒の時間制限と 20,000,000 バイトの JSON 転送上限が含まれる。音声全体の準備では、発話確率の低い状態が 2 秒続く区間、端から各 250 ms 内側の余白、圧縮率の差、実測に基づく分割位置の引き直し、強制分割時の要確認、PCM の全範囲の網羅を確認する。旧評価用 AI データベースを変更せずに拒否すること、旧プラン・ハッシュ・プロファイルとの互換、サービス別上限、結果不明時の保留、全体の送信直列化、クォータ枯渇、トークン・時間の精算、サービス切替、古い準備結果の拒否、遅延応答、出典・音声の改変も検証する。実サービスを使う場合は対象入力と費用上限について別途承認を得る。[Vertex 検証 CLI](vertex-verification.md)

<a id="state-and-ui-verification-boundaries"></a>

## 状態と UI の検証範囲

| 対象 | テストと確認項目 |
| --- | --- |
| 字幕の装飾と復習予定 | [字幕テスト](../crates/core/src/subtitles.rs)は ASS、ルビ、装飾・カラオケタグ、HTML 実体参照と、通常の `&`・`<` の維持を検証する。[復習ストアのテスト](../crates/core/src/store/cards.rs)は間隔プレビューと実評価の一致、世代と現在値の照合による取り消し、並行した本文編集の保持を確認する。 |
| 学習データの転送 | [転送テスト](../crates/core/src/transfer.rs)は JSON・ZIP での出典と復習予定の保持、用例ごとの音声、サイズ制限、失敗時のファイル・ストア保護を確認する。[復元テスト](../crates/desktop/src/application/transfer/restore_tests.rs)は確認済みスナップショットへの結び付け、独立した音声フォルダーへの展開、復元後の警告を扱う。 |
| AI の実行権・送信・証跡・保留・再試行・復旧 | [送信台帳](../crates/ai/src/ledger/dispatch.rs)、[Vertex ワーカー](../crates/ai/src/vertex.rs)、オフラインのワーカーと SQLite 台帳のテスト。 |
| 承認・再試行・結果不明・サービス分離の境界 | [境界の再現テスト](../crates/ai/src/vertex/fault_tests/model_boundary_replay.rs)は実ワーカーと SQLite を使い、キャンセル、精算失敗後に残る証跡、再承認をまたぐ 429・結果不明の保留、古い完了通知、保管した応答による精算を検証する。 |
| 手編集と公開権限 | [字幕公開の順序テスト](../crates/core/src/store/transcript_publication_order_tests.rs)は二つの依頼と三つの初期字幕から始まる 1,260 通りのストア履歴を実行する。正確な字幕と音声範囲、非接触・隣接・重なり・包含、編集・削除・移動、部分・重複応答、再起動と出典の切り離しを扱う。 |
| 変更世代と遅延読み込み | [UI セッション](../crates/desktop/src/ui/session.rs)は変更前後のチェックポイントを検査し、読み込み中に無効化されたスナップショットを再取得する。[GPUI テスト](../crates/desktop/src/ui/tests.rs)は自動保存の遅延、画面遷移、処理の完了待ちと書き込み確定を組み合わせて実際のコンポーネントを操作する。 |
| 操作領域・キーボード・ホイール | [キーボード](../crates/desktop/src/ui/tests/keyboard.rs)、[言語別 UI](../crates/desktop/src/ui/tests/language_ux.rs)、[全画面](../crates/desktop/src/ui/tests/study_fullscreen.rs)、[カードダイアログ](../crates/desktop/src/ui/tests/card_dialog.rs)、[レイアウト](../crates/desktop/src/ui/tests/layout_stability.rs)、[フォーム](../crates/desktop/src/ui/tests/form_stability.rs)、[ホイール](../crates/desktop/src/ui/tests/study_wheel.rs)の各テストで、日本語・英語の操作領域、`page_shortcut` の適用範囲、通常・全画面での Esc 後のフォーカス、IME の `marked_text_range`、字幕のドラッグ選択、`SourceForm` の音声プレビューと語句入力、復習の絞り込み・自動再生を扱う。 |
| 入力の保持と復元 | [編集コントローラー](../crates/desktop/src/controller/editing.rs)は遅れた保存・再取得結果、新しい生入力、復元による無効化を検証する。[エディターのライフサイクル](../crates/desktop/src/ui/editors/tests.rs)と[出典エディター](../crates/desktop/src/ui/source_editors/worker.rs)は世代変更、実行中の書き込み完了待ち、読み込み直後の終了、新しい入力の保存、同じ下書きの再表示を扱う。 |

<a id="routine-checks"></a>

## 通常のチェック

[rust-toolchain.toml](../rust-toolchain.toml) の Rust、`cargo-nextest`、`cargo-deny` を用意し、リポジトリのルートで以下を実行する。`.cargo/config.toml` は出力先を `work/target` に指定している。[Cargo.toml](../Cargo.toml) の既定メンバーは `crates/core`、`crates/tools`、`crates/ai`。デスクトップの `surtitle` と `surtitle-ai-validation` を含めるには `--workspace` または `-p` を使う。ワークスペース対象外のパッチクレートは個別にテストする。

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

製品の依存関係は `cargo tree --locked --package surtitle --no-default-features --edges normal,build --prefix none --format "{p}|{f}"` で確認する。ブラウザーランタイムおよび開発専用機能（`development-validation`、`e2e-fixtures`、`e2e-test`、`test-support`）の除外は CI と[パッケージ処理](../native/windows/package.ps1)でも検査する。

プラットフォーム依存の Rust を変更した場合は、公開前に Windows と Linux の両方でビルド、ワークスペースのテスト、警告をエラーとする Clippy を実行する。Linux には [Dev Container](../.devcontainer/README.md) を使用できる。Windows ではワークスペース外のバックエンドを `cargo test -p gpui-pre-windows --lib --locked` で追加検証する。

<a id="subtitle-parser-fuzzing"></a>

### 字幕パーサーのファジング

Linux x86-64 環境に[ファジングのワークフロー](../.github/workflows/fuzz.yml)指定の `cargo-fuzz` を入れる。Dev Container ではインストール前にリポジトリルートで `RUSTUP_HOME="$PWD/work/rustup-fuzz"` を設定し、`$CARGO_HOME/bin` を `PATH` に追加する。ルートから以下を実行する。

```sh
cd fuzz
mkdir -p ../work/test-results/fuzz/corpus
cargo fuzz-subtitles
```

`fuzz` ディレクトリで固定の Rust nightly を選ぶ。ワークスペースのロックファイルを使い、日本語の SRT と WebVTT を初期入力とする。1 回 60 秒間、解析、字幕区間が正の長さであること、開始時刻の順序を検証する。生成入力と失敗時の資料は `work/test-results/fuzz/` に置く。

<a id="isolated-native-development-checks"></a>

## 隔離したネイティブ開発環境での検証

フィクスチャを含む開発ビルド（`cargo build -p surtitle --features e2e-test --locked`）の起動には `SURTITLE_E2E_DATA_DIR` に明示的な絶対パスが必要である。フィクスチャビルドや `cargo run -p surtitle-core --example seed_fixture` の保存先として、通常の `%LOCALAPPDATA%\app.surtitle.desktop` を使わない。

<a id="windows-desktop-operation-tests"></a>

### Windows デスクトップの操作テスト

操作できる Windows デスクトップで `pwsh native/windows/native-prepare.ps1 -WithDevModel` を実行し、ランタイムとモデルを用意する。`SURTITLE_TEST_FFMPEG` に FFmpeg 実行ファイルの絶対パスを設定し、同じ場所に ffprobe を置く。

```powershell
pwsh -NoProfile -STA -File native/windows/ui-e2e.ps1
```

Windows CI ではこのテストでファイル選択ダイアログを開き、生成した動画を登録し、音声準備中も再生位置がゼロに留まることを確かめる。模擬サービスへの送信を承認して返された字幕を利用し、学習、設定、作品管理、データ転送、送信中断後の復旧も操作する。`-Scenario core` は初回登録と文字起こし、`-Scenario multi` は複数ファイル選択、`-Scenario faults` は中断と再起動を対象とする。日本語 IME を使用できる端末では `-JapaneseIme` を付け、カードエディターの未確定入力と Escape を確認できる。別に準備した候補ランタイムは `-ResourceDir` で指定する。使い捨てプロファイルは `work/ui-e2e`、診断資料は `work/test-results/ui-e2e` に残る。

`-Scenario 10-learning` は登録、文字起こし、カード作成、復習を実行する。試聴前の `candidate-before-preview.png` と保存直前の `candidate-before-save.png` を比べると、「新しいカードにする」の描画と位置を確認できる。撮影にはプレーヤーの画素テストと共通の DXGI Desktop Duplication を使う。対象ウィンドウが前面にあり、クライアント領域全体が一つのモニターに表示されている状態で実行する。別のウィンドウが重なる場合は、テストウィンドウを一時的に最前面にして再確認する。それでも隠れていれば撮影は失敗する。4 秒待っても単色のフレームしか届かない場合は、最後の画像を残して失敗を報告する。

`candidate-before-save.json` には操作段階ごとの応答、保存ボタンの UI Automation 状態、画面座標とヒット対象が残る。画面座標から `clientOrigin` を引くと PNG 上の位置になる。`candidate-timeline.jsonl` は DB コミットが返った時刻、候補が減った一覧を GUI が受け取った時刻、復習ボタンにフォーカスを移す前後を UTC で記録する。

応答確認が2回続けて失敗すると、`candidate-hang.json` に最初の確認の開始・タイムアウト・停止確定の時刻、GUI スレッド ID、前面ウィンドウとテストプロセスのウィンドウの所有関係・表示状態が残る。Windows CI は通常ミニダンプを一時採取し、同じビルドの PDB を使って `candidate-thread-stacks.txt` にスタックを出力する。ダンプは解析後に削除する。解析失敗時は同じテキストにデバッガーの出力が残る。CI は E2E の前に専用プロセスを意図的に待機させ、GUI スレッドの既知の関数名まで取得できることを確認する。

失敗時点の候補・カード・音声付きカードの件数は `candidate-save-state.json`、例外は `failure.json`、実行シナリオは `scenarios.json` で確認する。

設定本文をスクロールすると、サービス切り替えやモデル候補を閉じるボタンが固定ナビゲーションやフッターに隠れることがある。E2E は対象のボタンを含む設定パネルにホイール入力を送り、ボタン全体がパネル内に入り、中央がそのボタンに当たることを確かめてから押す。

手動で試すには、新規の絶対パスを `SURTITLE_E2E_DATA_DIR` に指定し、`SURTITLE_E2E_AI_SCENARIO=success` で同じビルドを起動する。Vertex AI と OpenAI のテストモデルを構成する。ほかに `missing-usage`、`rate-limited-once`、`unknown-outcome`、`hold-response`、複数の依頼を必要とする `partial-failure` を選べる。音声は通常のアプリの経路でローカル準備・承認し、サービスの応答とモデル一覧はフィクスチャで供給する。

実際のローカル FFmpeg・ffprobe で候補から復習までを通すには、`SURTITLE_TEST_FFMPEG` を設定し、`cargo test -p surtitle --locked --features e2e-test notebook_flow -- --ignored` を実行する。テストプラットフォーム上の実 GPUI コンポーネントにマウス・キーボード入力を送り、一時プロファイルにカード音声を作成する。

テストプラットフォームでは表示中のタブ・カードだけをマウントすること、下書きの保持、IME 未確定範囲、操作領域の安定、パネル幅の変化と動きを減らす設定を確認する。NativeView のテストは仮想の端数 DPI で描画順、クリップ、キャッシュ再描画を検査する。Windows レンダラーでは ClearView と代替の上書き経路で透過や重なりを確認し、ネイティブ HWND では子ウィンドウ移動・リサイズ後の不透明な背景を確認する。Windows UI Automation は実際のアクセシビリティツリーからサイドパネルの操作部や復習の答えの表示状態を検査する。ダイアログは終了条件、次のダイアログへの引き渡し、最初の提出フレームを対象とする。テストプラットフォームの結果から物理的な D3D11 合成、実 IME、音声出力、複数モニター間の DPI 変化、実サービスの文字起こし精度は判定できない。

Windows バックエンドの `composition_video_tests` は専用の非アクティブウィンドウと Desktop Duplication を使い、該当クライアント領域だけを CPU に取得する。まず映像と UI の提出を意図的に分けてマーカーのずれを検出できることを確認し、続いて製品の一括提出で動きの反転、マーカーの一致、アスペクト比、クリップ、黒い背景を確認する。別の GPU テストで、切り離し、表示権限の無効化、描画対象の破棄まで所有権を検証する。デスクトップの `composition_tests` には `SURTITLE_RESOURCE_DIR` に用意した DLL とローカルの D3D11 対応環境が必要である。

実機のピクセル測定を再現するには、対話可能なデスクトップで `cargo build -p surtitle --example native_host --features e2e-test --locked` を実行する。`SURTITLE_NATIVE_HOST` をビルドしたサンプルの絶対パスに、`SURTITLE_RESOURCE_DIR` と `SURTITLE_TEST_FFMPEG` を準備済みのリソースと FFmpeg に設定する。実機の受け入れ検証では `SURTITLE_E2E_REAL_RENDERER=1` を指定する。モニターを二台接続した環境では `SURTITLE_TEST_MOVE_MONITOR=1` でホストを移動し、各画面の DPI とデコードした緑色のサンプルを記録できる。

```sh
cargo nextest run -p gpui-pre-windows --lib --locked --profile required --run-ignored only --ignore-default-filter --no-tests fail -E 'test(native_host_player_keeps_video_and_ui_markers_together)'
```

ホストで開くのは中央線を描いた生成クリップだけである。まず物理 30 ピクセルの意図的なずれが検出されることを確認し、続いて六か所以上で 24 枚以上の実キャプチャを取得し、各マーカーが物理 1 ピクセル以内で一致することを検証する。キャプチャが取れなかった場合やテスト選択が空の場合は未検証とする。

<a id="explicit-rust-integration-suites"></a>

## 明示的に実行する Rust 統合テスト

実メディア・ネイティブ DLL を使うテストは `#[ignore]` を付け、前提を満たす環境で個別に実行する。

| 前提 | クレート・対象 |
| --- | --- |
| `SURTITLE_TEST_FFMPEG` に FFmpeg の絶対パス、同じディレクトリに ffprobe | `surtitle --features e2e-test` の `application::media_tools::card_audio::tests::installed_ffmpeg_preserves_native_rate_wav_tail_without_padding` と `installed_ffmpeg_preserves_source_clock_and_cleans_failed_outputs`。`surtitle-tools` の `command::tests::multitrack_extraction_preserves_selected_stream`。`surtitle-ai --no-default-features` の `prepare::encoding::file_tests::openai_file_real_encoding_splits_only_oversized_files_and_preserves_pcm`。 |
| Windows、`pwsh -File native/windows/native-prepare.ps1 -WithDevModel` 実行済み、`SURTITLE_RESOURCE_DIR` に `work/resources` | `surtitle --features e2e-test` の `player::subtitle_tests::real_mpv_load_restores_position_and_maps_audio_stream`、`player::native::composition_tests::*`、`application::transfer::restore_tests::real_mpv_restore_reconciles_resume_audio_subtitles_and_stale_ticks`、`ui::tests::study_wheel::applied::*`。 |
| 上記の Windows 前提に加え `SURTITLE_TEST_FFMPEG` | `surtitle-ai --no-default-features` の `prepare::tests::real_silero_and_ffmpeg_preserve_selection_time` と `prepare::tests::real_preparation_failures_remove_receipts_and_temporary_files`。 |
| 追加の音声フィクスチャ | `prepare::spoken_pause_test::real_spoken_audio_and_interior_pause_require_only_local_warning_review` は `SURTITLE_SPOKEN_FIXTURES` に LibriSpeech test-clean の `1089-134686-0001.wav` と `1089-134686-0003.wav` を要求する。 |

個別実行は [CI ワークフロー](../.github/workflows/ci.yml)に合わせて `cargo nextest run ... --profile required --run-ignored only --ignore-default-filter --no-tests fail -E '...'` を使う。Nextest の JUnit 出力先は `work/test-results/nextest/`。生成したテスト結果とパッケージは Git の対象外である `work/` 以下に置く。オフラインフィクスチャの保守は[固定 AI 応答](../crates/ai/tests/fixtures/README.md)を参照。
