# ネイティブビルドと配布

## Windows 用の libmpv を用意する

Windows 版は mpv の公開 D3D11 描画 API を使い、描画に `gpu-next` を指定します。[ソースカタログ](../native/build/sources.json)で mpv と依存ライブラリのコミットと SHA-256 を固定しています。

再生ワーカーは D3D11 の描画結果を CPU 側に読み戻し、最新のフレームだけを保持します。GPUI Fast はそのフレームを動的テクスチャに転送し、映像と操作パネルを同じシーンに描きます。転送量を抑えるため、映像の表示枠に合わせて描画解像度を段階的に変えます。

リポジトリ直下で、次のどちらかの方法でビルドします。出力先には新しい `work/native-ci-artifact` を使い、親ディレクトリにシンボリックリンクを使わないでください。同じコミットの[ネイティブビルド](../.github/workflows/native-build.yml)の成果物をこのディレクトリに展開しても構いません。

### wslc

```powershell
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
New-Item -ItemType Directory -Path work/native-ci-artifact | Out-Null
wslc build --progress plain --file native/build/Dockerfile --target export --output type=tar,dest=work/native-ci-artifact.tar .
tar -xf work/native-ci-artifact.tar -C work/native-ci-artifact
```

### Docker Buildx

```sh
docker buildx build --file native/build/Dockerfile --target export --provenance=false --output type=local,dest=work/native-ci-artifact .
```

## ランタイムと対応ソースを確認する

`work/native-ci-artifact` に `mpv-2.dll` と `libmpv-source.tar.gz` がそろったら、Windows x64 で実行します。

```powershell
pwsh -File native/windows/native-prepare.ps1 -WithDevModel
pwsh -File native/windows/native-smoke.ps1
```

準備時に[対応ソースの検査](../native/test-libmpv-source.ps1)で、アーカイブ内のビルド手順と各ソースのハッシュを照合します。`-WithDevModel` はテスト用の VAD モデルが必要な場合に指定します。

スモークテストは libmpv の初期化、クライアント API のバージョン 2.7 以上の 2.x 系、描画関数の公開と旧独自関数の不在を確認します。映像の表示は [Windows 実機テスト](testing.md)で確認してください。

## 対応ソースからオフラインで再ビルドする

ツールチェーンを用意したあと、配布する対応ソースを読み取り専用でマウントし、ネットワークを無効にして再ビルドします。再ビルドした DLL と対応ソースは `work/native-offline-output` に出力されます。

```powershell
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
pwsh -File native/test-libmpv-source.ps1
wslc build --file native/build/Dockerfile --target toolchain --tag surtitle-libmpv-toolchain .
$inputs = (Resolve-Path work/native-ci-artifact).Path
$outputs = (New-Item -ItemType Directory -Path work/native-offline-output).FullName
wslc run --rm --network none --env PYTHONDONTWRITEBYTECODE=1 --mount "type=bind,source=$inputs,target=/inputs,readonly" --mount "type=bind,source=$outputs,target=/out" surtitle-libmpv-toolchain bash -ec 'mkdir -p /build /workspace && tar -xzf /inputs/libmpv-source.tar.gz -C /workspace native/build && tar -xzf /inputs/libmpv-source.tar.gz -C /build source-cache && bash /workspace/native/build/native-build.sh /workspace /build'
pwsh -File native/test-libmpv-source.ps1 -Archive work/native-offline-output/libmpv-source.tar.gz
```

## Windows インストーラー

Python 3、`cargo-about`、NSIS の `makensis.exe` を PATH に置きます。`work/native-ci-artifact` の成果物からランタイムを準備し、スモークテストを実行してからインストーラーを作成します。

```powershell
pwsh -File native/windows/package.ps1
```

配布用 DLL の取得元と告知は[ランタイム定義](../native/runtime-windows-x64.json)にあります。[パッケージ処理](../native/windows/package.ps1)は[依存検査](../packaging/check-production.py)を実行します。外部 FFmpeg の構成を記録した場合も、再配布時にはライセンスを確認します。
