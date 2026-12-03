<a id="windows-accessibility-and-callback-lifecycle"></a>

# Windows のアクセシビリティとコールバックの寿命

このディレクトリは `gpui-pre-windows` 0.3.15（Apache-2.0）を基にしている。対応する Zed の `gpui_windows` コミットは `a36d4850f3c087bfef8a3552e2e15d72d97efdf4`。上流のメタデータとライセンスは `Cargo.toml.orig` と `LICENSE-APACHE` に保持し、Cargo が生成するキャッシュは含めない。取得した crates.io アーカイブの SHA-256 は `b0613af77cece0b3ed9086a77a4f799010ff9f0ce2be32766e5eea738a7c1858`。

Surtitle の変更は、ウィンドウが `WM_DESTROY` を受けた時点で AccessKit アダプターを終了する。閉じるコールバックや HWND の無効化よりも先に、COM を呼び出す前にアダプターの格納先を空にする。これにより、入れ子になった `WM_GETOBJECT` から破棄途中のプロバイダーを返さない。Microsoft 指定の null 引数による `UiaReturnRawElementProvider` の破棄通知も送る。対象はメインウィンドウと所有ウィンドウの両方で、表示中のアクセシビリティ機能を維持する。

終了処理がないと、保持された UIA 子要素が無効になった HWND に `ClientToScreen` を呼び出し、AccessKit が異常終了する。null の通知だけでも再現する。回帰テストでは非表示のウィンドウと所有ウィンドウを破棄した後まで UIA 子要素を保持し、`UIA_E_ELEMENTNOTAVAILABLE` を確認する。フォアグラウンド化や物理入力は不要。Windows で次を実行する。

```sh
cargo test -p gpui-pre-windows --lib destroyed_window_retained_uia_provider_is_unavailable --locked
```

マニフェストで追加した `Win32_UI_Accessibility` はこの破棄通知に使う。上流が HWND の破棄前にアダプターを終了し、保持中のプロバイダーを使う回帰テストを通過したら、この変更を削除できる。実行中の COM 操作はキャンセルしないため、そのほかの AccessKit の並行処理に伴う競合は別途扱う。

<a id="video-composition-and-paint-order"></a>

## 映像の合成と描画順

Windows バックエンドは映像サーフェスを GPUI の NativeView として登録する。GPUI サーフェス上で、描画順に従ってクリップされた映像表示領域をクリアし、後続のオーバーレイを保つ。映像とレターボックスの余白の両方で、映像より上にある GPUI の透明な入力領域が操作を受け取る。上側の DirectComposition ターゲットはサーフェスの更新と準備済みの映像配置を一度のトランザクションで公開する。下側のターゲットはネイティブ子ウィンドウの下に不透明な背景を用意する。バックエンドのテストは二通りのアルファクリア、切り離しをまたぐ所有権、レンダラーとネイティブ Player の実際のコンポジター出力を検査する。

<a id="owned-dialogs"></a>

## 所有ウィンドウのダイアログ

非表示のうちに最終位置を適用し、レンダラーが最初のフレームを提出してから表示する。所有元を再度有効にしてから破棄を通知することで、後続処理が次のダイアログを一回だけ開ける。

本プロジェクトで使える GPUI Kit の Windows バックエンドが、同じ NativeView 合成・入力、ダイアログの初回フレーム表示、クリップボード競合、保持中のプロバイダー、閉じる処理の寿命を検証するテストを通過したら、この Windows フォークを削除できる。

<a id="deferred-display-notifications"></a>

## ディスプレイ変更通知の遅延

保存済みのウィンドウ位置を復元すると、`Application::run` が GPUI の App を可変借用している間に `WM_MOVE` が同期配送されることがある。そこでモニター変更を即座に GPUI のディスプレイオブザーバーに通知すると、App を再度借用してネイティブウィンドウプロシージャをまたぐ異常終了が発生した。`WM_DISPLAYCHANGE` も同じ経路を通る。

上流と同様、現在のディスプレイを即座に記録し、オブザーバーはフォアグラウンドのエグゼキューターに予約する。Surtitle は予約した処理にウィンドウへの弱参照だけを持たせ、ウィンドウを閉じる際にオブザーバーを終了する。配送待ちの通知や、自分のウィンドウを閉じるコールバックが、終了後のオブザーバーを呼び出したり再登録したりすることを防ぐ。同等のスケジューリングが上流に入り、次の回帰テストを通過したら、この変更を削除できる。

サブプロセスのテストは非表示でフォーカスのない GPUI ウィンドウだけを開き、実際の起動時の App 借用中に `WM_DISPLAYCHANGE` を送る。実際の GPUI オブザーバーへの遅延配送、ネイティブ表示状態の即時更新、アプリの応答、配送前・配送中に閉じる動作を確認する。二台目のモニター、物理入力、拡大率変更は不要。Windows で次を実行する。

```sh
cargo test -p gpui-pre-windows --lib startup_display_change_is_deferred_and_pending_notifications_respect_close --locked
```

<a id="null-safe-credential-pointer-access"></a>

## 認証情報ポインターの null 検査

`src/platform.rs` の `read_credentials` と `tests::round_trip_credential` は、`CredReadW` の出力ポインターを `credentials.as_ref()` で変換する。テスト側でも null を確認し、有効なポインターだけを解放する。配布版 0.3.15 の製品コードは生の `&*credentials` を参照する前に null を確認していたが、テストヘルパーでは生ポインターを直接参照していた。両方の呼び出し箇所で上流が null を扱える `as_ref()` に移行したら、この変更を削除できる。

実装と API の根拠は[固定した GPUI バックエンド](https://github.com/zed-industries/zed/blob/a36d4850f3c087bfef8a3552e2e15d72d97efdf4/crates/gpui_windows/src/events.rs)と [Microsoft の破棄通知仕様](https://learn.microsoft.com/en-us/windows/win32/api/uiautomationcoreapi/nf-uiautomationcoreapi-uiareturnrawelementprovider#remarks)を参照。
