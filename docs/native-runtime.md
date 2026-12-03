<a id="native-runtime-and-packaging"></a>

# ネイティブランタイムとパッケージ

Windows x64 版にはソースからビルドした `mpv-2.dll` と公式 CPU 版 ONNX Runtime の `onnxruntime.dll`・`onnxruntime_providers_shared.dll` を含める。配置、ライセンス表示、対応する libmpv ソースアーカイブ、前提ソフトウェアは[ランタイムマニフェスト](../native/runtime-windows-x64.json)で指定する。CLI の FFmpeg・ffprobe と Silero は個別の管理ダウンロードとして扱う。

<a id="dependency-inputs-and-updates"></a>

## 依存関係の入力と更新

| 入力 | 正本 |
| --- | --- |
| Ubuntu 24.04 ビルドイメージ | [共通 Dockerfile](../native/build/Dockerfile) の `ubuntu-base` ステージで、ネイティブビルド、Linux テスト用 FFmpeg、Dev Container が使用するマルチプラットフォームイメージのインデックスを固定する。 |
| mpv、FFmpeg、dav1d など libmpv のソース | [sources.json](../native/build/sources.json) にリポジトリ、ref、固定コミット、アーカイブの SHA-256、子ソースの展開先を定義する。取得 URL とファイル名はここから導く。 |
| 公式 ORT、libmpv の場所、ライセンス表示、Silero、VC Runtime | [runtime-windows-x64.json](../native/runtime-windows-x64.json)。libmpv の `sourceId` がソースカタログを参照する。表示用バージョンは取得先の選択に使わない。 |
| Rust ツールチェーンとコンパイラー最低版 | [rust-toolchain.toml](../rust-toolchain.toml) と [Cargo.toml](../Cargo.toml) の `rust-version`。 |

mpv・FFmpeg を更新するときは変更された子ソースも含め、ref、コミット、ソースハッシュを一緒に変更する。ORT は公式ランタイムの URL、アーカイブ内のパス、ライセンス表示を更新する。Silero のバージョン・コミット・URL・モデルとライセンスのハッシュ、VC Runtime の最低版・URL・ファイルはランタイムマニフェストに置く。生成された Rust のモデル定数はコミットしない。

ソースのハッシュは取得した入力を特定する。再ビルドした DLL はバイナリハッシュの一致を受け入れ条件にしない。FFmpeg の D3D11VA・DXVA2 の明示的な設定とデコーダー検証を維持する。管理 FFmpeg CLI と libmpv が使うライブラリはビルドが異なるので、抽出とハードウェア再生をそれぞれ検証する。ランタイム・モデルを更新した場合は、バージョン番号や時間測定に加えて、再生、VAD・チャンク境界、キャンセル、入力元・サンプルの網羅を確認する。

固定版 mpv に[専用の合成ブリッジ](../native/build/patches/mpv-owned-composition-swapchain.patch)を適用する。再生コアのロック下で `IDXGISwapChain1` の所有権付き参照を一つ取得して渡すため、ビデオ描画スレッドの待ち合わせは不要である。固定版は初期化バリアに達する前にスワップチェーンを公開し、再生コアで保護された終了処理でのみ解放する。mpv 更新時はこの条件を再確認する。借用のみの公開プロパティ `display-swapchain` はこの受け渡しには使用できない。インストールされる上流のクライアント API は維持する。パッチ変更時はランタイムの再ビルドと準備を行う。ビルドレシピと対応ソースアーカイブの両方にパッチを含める。

同じソースカタログの `public-d3d11` バリアントは mpv、libplacebo、その子の Vulkan-Headers を差し替える。配布版のブリッジを適用せず、上流の D3D11 Render API と `gpu-next` レンダラーの選択をビルドする。対応ソースの `native/build/selected-variant` に構成を記録し、配布用 libmpv のライセンス表示に mpv コミットを記録する。開発版を正式採用する前に実 Player、異なる DPI 間の移動を含む対話的な合成、パッケージ版再生、ライセンス表示、対応ソースを検証する。両方の API 機能を含む正式タグが出た際は、検証済み開発版を比較基準として安定版でも同じ検証を繰り返す。[上流の API 変更履歴](https://github.com/mpv-player/mpv/blob/6a981983120a7008d206bfd754837749ab8ea128/DOCS/client-api-changes.rst)、[受け入れテスト](testing.md)

<a id="build-and-prepare-native-inputs"></a>

## ネイティブ入力のビルドと準備

リポジトリのルートから新規の `work/native-ci-artifact/` を出力先にし、その上位のディレクトリにはシンボリックリンクを使わない。バックエンドは端末ごとに選択する。wslc はビルド結果を tar ファイルに書き出して展開する。こうするとバイナリ出力が端末や PowerShell パイプラインを通らない。

```powershell
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
New-Item -ItemType Directory -Path work/native-ci-artifact | Out-Null
wslc build --progress plain --file native/build/Dockerfile --target export --output type=tar,dest=work/native-ci-artifact.tar .
tar -xf work/native-ci-artifact.tar -C work/native-ci-artifact
```

Docker Buildx を選択した端末では同じレシピを次のように使う。

```sh
docker buildx build --file native/build/Dockerfile --target export --provenance=false --output type=local,dest=work/native-ci-artifact .
```

出力は `mpv-2.dll` と `libmpv-source.tar.gz`。CI では同じディレクトリにビルド成果物を取得する。準備とパッケージ処理はこの場所を直接使い、追加のコピーやマニフェストの書き換えは不要。どちらのバックエンドもソースとレシピに基づいてステージをキャッシュし、`--no-cache` で再ビルドできる。

公開 API の候補版は、リポジトリルートから新規の `work/native-candidate/artifact` を用いて同じレシピを実行する。準備時には通常の ORT キャッシュを再利用する。生成した `work/native-candidate/installer` のインストーラーには、対応する `work/native-candidate/artifact/libmpv-source.tar.gz` を組み合わせる。

```powershell
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
New-Item -ItemType Directory -Path work/native-candidate/artifact -Force | Out-Null
wslc build --progress plain --file native/build/Dockerfile --target export --build-arg MPV_VARIANT=public-d3d11 --output type=tar,dest=work/native-candidate/runtime.tar .
tar -xf work/native-candidate/runtime.tar -C work/native-candidate/artifact
pwsh -File native/windows/native-prepare.ps1 -PublicD3D11 -WithDevModel
pwsh -File native/windows/native-smoke.ps1 -PublicD3D11
pwsh -STA -File native/windows/ui-e2e.ps1 -ResourceDir work/native-candidate/resources
pwsh -File native/windows/package.ps1 -PublicD3D11
```

出力した DLL をオフラインで再現する場合は、Ubuntu の前提パッケージを取得できるうちに `toolchain` イメージをビルドする。対応ソースアーカイブには選択したバリアントのソースキャッシュとレシピを含む。上記の候補版アーティファクトから再現する場合は新規の出力ディレクトリを使う。

```powershell
wslc build --file native/build/Dockerfile --target toolchain --tag surtitle-libmpv-toolchain .
$inputs = (Resolve-Path work/native-candidate/artifact).Path
$outputs = (New-Item -ItemType Directory -Path work/native-candidate/offline-output).FullName
wslc run --rm --network none --env PYTHONDONTWRITEBYTECODE=1 --mount "type=bind,source=$inputs,target=/inputs,readonly" --mount "type=bind,source=$outputs,target=/out" surtitle-libmpv-toolchain bash -ec 'mkdir -p /build /workspace && tar -xzf /inputs/libmpv-source.tar.gz -C /workspace native/build && tar -xzf /inputs/libmpv-source.tar.gz -C /build source-cache && bash /workspace/native/build/native-build.sh /workspace /build'
```

libmpv は FFmpeg ライブラリ、dav1d、描画・字幕用の依存関係とともにビルドする。FFmpeg のプログラム・ネットワークプロトコル、Vulkan、OpenGL は無効にし、D3D11・WASAPI、CPU の AV1 デコーダー、明示的に選択したハードウェアデコーダーを有効にする。

Windows で準備と起動の確認を行う。

```powershell
pwsh -File native/windows/native-prepare.ps1
pwsh -File native/windows/native-smoke.ps1
```

準備処理は DLL とライセンス表示を配置し、公式 ORT アーカイブを取得する。Silero 統合テスト用には `-WithDevModel` を付ける。スモークテストは選択した DLL をロードし、mpv と ORT を初期化する。ファイル不足、ロード失敗、初期化失敗はエラーとなる。キャッシュしたビルドでも現在の[アプリと統合テスト](testing.md)を実行する。

GPUI アプリは UI の下に libmpv のスワップチェーンを配置し、映像の位置と対応する UI ピクセルを一つの DirectComposition トランザクションで公開する。字幕と操作部は映像面の外にある。単独のネイティブホストは子ウィンドウ経路を維持する。この経路を変更したときは、実際の Windows ハードウェア上で映像、コーデック・音声トラック選択、シーク、リピート、入力を確認する。[ネイティブ描画](architecture.md#study-surface-and-native-rendering)

### 再生診断

起動前に `SURTITLE_PLAYBACK_DIAGNOSTICS` を設定すると診断を記録できる。既存のローカルディレクトリ内に、新しい JSONL ファイルの絶対パスを指定する。通常ビルドでは最短 250 ms 間隔、最長 10 分、最大 8 MiB で libmpv をサンプリングする。明示的な指定がない場合はファイルを作らず、既存ファイルは上書きしない。出力失敗時はログ記録だけを無効にして再生を続ける。上限付きのバックグラウンドライターがディスク書き込みを担当し、キューがあふれた場合は `samplesOmitted` に記録する。

各サンプルには未加工プロパティ、取得できない場合の `null` と mpv エラーコード、選択トラック、レンダラー・デコーダー、元ファイルの**パス**の SHA-256、UTC・単調時計の時刻、プロパティの読み取り時間が含まれる。`interval.avSyncEligible` が成立するには基準サンプル取得後に実際の A/V 再生が進んでいる必要がある。読み込み、シーク、リセットは区間を無効化する。画面に表示された再生を扱う場合は `surfaceVisible`、連続した記録、プロパティの取得も確認する。世代が同じだけでは連続性を保証しない。

デコーダー・VO のドロップ数は、この連続区間の両端の生カウンターの差を使う。Windows コンポジターや表示機器のドロップ数はこの値では測れない。`avsync` は秒単位で、mpv が音声出力遅延を反映した再生クロックと、映像の PTS・時間補正を比較した値である。スピーカーとディスプレイから実際に届く時刻は別に測定する。サンプリング自体の負荷があるため、解釈の前に実際の間隔、読み取り時間、欠損値、記録漏れを確認する。終了時にはキューの末尾が残ることがあり、最後に完全に記録されたサンプルまでが測定区間となる。

<a id="microsoft-prerequisites"></a>

## Microsoft の前提ソフトウェア

アプリと ORT にはシステム側の Microsoft x64 VC Runtime（`VCRUNTIME140.dll`、`VCRUNTIME140_1.dll`、`MSVCP140.dll`、`MSVCP140_1.dll`）が必要である。[NSIS フック](../native/windows-prerequisite.nsh)と [PowerShell ヘルパー](../native/vc-prerequisite.ps1)はレジストリのインストール情報、ファイル、最低バージョン、Microsoft の署名を確認する。

対話形式のセットアップは Microsoft のインストーラーをダウンロードして開く前に本人に確認する。サイレントな前提ソフトウェアの導入や自動再起動は行わない。サイレントセットアップで前提が不足している場合の終了コードは 1603。有効なランタイムが既にある端末ではオフラインでセットアップできる。

<a id="standard-nsis-installer"></a>

## 標準 NSIS インストーラー

[プロジェクトの NSIS インストーラー](../packaging/windows.nsi)、VC 前提条件フック、[パッケージスクリプト](../native/windows/package.ps1)を使う。[アプリ識別情報](../packaging/app.json)はユーザー単位のインストール名とプロファイル名を保持する。[元 SVG](../public/surtitle.svg) から作成した[アイコン](../packaging/surtitle.ico)と[リソース定義](../packaging/surtitle.rc)を `surtitle.exe`、NSIS セットアップ、アンインストーラーに使用する。リリース情報は Cargo ワークスペースのバージョン、VC 前提条件は[ランタイムマニフェスト](../native/runtime-windows-x64.json)に従う。`cargo-about`、NSIS の `makensis.exe`、準備済みの `work/resources/native/` を用意して次を実行する。

```powershell
pwsh -File native/windows/package.ps1
```

パッケージ処理は製品の依存関係にブラウザーランタイムや開発専用機能がないことを確認する。[ライセンステンプレート](../packaging/licenses.hbs)と [about.toml](../about.toml) に基づき `cargo-about` で `work/resources/notices/rust.html` を生成し、サードパーティの表示を `work/resources/notices/` に収録する。`cargo build --release --locked --package surtitle --no-default-features` でビルドし、`work/target/release/bundle/nsis/Surtitle_<version>_x64-setup.exe` を生成する。使用するツールのパスは `SURTITLE_NSIS_COMPILER` と `SURTITLE_CARGO_ABOUT` で指定できる。リリース実行ファイルがビルド済みの場合は `-NoBuild` で Cargo の再ビルドを省ける。

CI で `refs/tags/vX.Y.Z` がプッシュされると、`publish` ジョブがタグ・コミットと `Cargo.toml`・`origin/main` の対応を確認する。`SHA256SUMS.txt` を生成し、インストーラー、`libmpv-source.tar.gz`、`SHA256SUMS.txt` を含む GitHub Release を作成する。
