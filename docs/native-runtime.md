# ネイティブビルドと配布

リポジトリ直下で、各端末のコンテナーエンジンに合わせて新規の `work/native-ci-artifact` へ出力します。出力先の親ディレクトリにはシンボリックリンクを使わないでください。CI の[ネイティブビルド](../.github/workflows/native-build.yml)から成果物を取得することもできます。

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

### D3D11 公開 API 候補版

候補版の成果物は専用のパスを使います。対話可能な Windows デスクトップでの条件は[実機テスト](testing.md)を参照してください。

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

配布する対応ソースからのオフライン再ビルドは、候補版のアーカイブを作成した後で実行します。

```powershell
wslc build --file native/build/Dockerfile --target toolchain --tag surtitle-libmpv-toolchain .
$inputs = (Resolve-Path work/native-candidate/artifact).Path
$outputs = (New-Item -ItemType Directory -Path work/native-candidate/offline-output).FullName
wslc run --rm --network none --env PYTHONDONTWRITEBYTECODE=1 --mount "type=bind,source=$inputs,target=/inputs,readonly" --mount "type=bind,source=$outputs,target=/out" surtitle-libmpv-toolchain bash -ec 'mkdir -p /build /workspace && tar -xzf /inputs/libmpv-source.tar.gz -C /workspace native/build && tar -xzf /inputs/libmpv-source.tar.gz -C /build source-cache && bash /workspace/native/build/native-build.sh /workspace /build'
```

## Windows インストーラー

[起動手順](../README.md)でランタイムを準備し、Python 3、`cargo-about`、NSIS の `makensis.exe` を PATH に置きます。

```powershell
pwsh -File native/windows/package.ps1
```

配布用 DLL の取得元と告知は[ランタイム定義](../native/runtime-windows-x64.json)、libmpv の入力は[ソースカタログ](../native/build/sources.json)にあります。[パッケージ処理](../native/windows/package.ps1)と[依存検査](../packaging/check-production.py)を通して作成します。外部 FFmpeg の構成を記録した場合も、再配布時にはライセンスを確認します。
