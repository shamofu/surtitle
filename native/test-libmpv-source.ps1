# SPDX-License-Identifier: GPL-3.0-or-later
[CmdletBinding()]
param([string]$Archive)
$ErrorActionPreference = 'Stop'

$manifest = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'runtime-windows-x64.json') | ConvertFrom-Json
$mpv = $manifest.components | Where-Object id -CEQ 'libmpv'
if (!$Archive) {
    $Archive = Join-Path (Split-Path $PSScriptRoot) $mpv.redistribution.correspondingSource.path
}
$build = Join-Path $PSScriptRoot 'build'
$catalog = Get-Content -Raw -LiteralPath (Join-Path $build 'sources.json') | ConvertFrom-Json
if (($catalog.sources | Where-Object id -CEQ $mpv.sourceId).commit -cne $mpv.version) {
    throw 'The libmpv runtime version must identify the mpv commit in sources.json.'
}

$expected = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
foreach ($source in $catalog.sources) {
    $expected.Add("source-cache/$($source.id)-$($source.commit).tar.gz", $source.sha256)
}
foreach ($file in 'Dockerfile', 'cross-win64.ini', 'native-build.sh', 'native-source-inputs.py',
        'native_source_manifest.py', 'sources.json', 'toolchain-win64.cmake') {
    $expected.Add("native/build/$file", (Get-FileHash -LiteralPath (Join-Path $build $file)).Hash)
}

# Hash each member in place. Never extract a supplied archive into the checkout.
$reader = $gzip = $null
$stream = [IO.File]::OpenRead((Resolve-Path -LiteralPath $Archive).Path)
try {
    $gzip = [IO.Compression.GZipStream]::new($stream, [IO.Compression.CompressionMode]::Decompress)
    $reader = [System.Formats.Tar.TarReader]::new($gzip)
    while ($entry = $reader.GetNextEntry()) {
        if ($entry.EntryType -eq 'Directory' -and $entry.Name -cin 'source-cache/', 'native/build/') { continue }
        if ($entry.EntryType -ne 'RegularFile' -or !$expected.ContainsKey($entry.Name)) {
            throw "Unexpected or duplicate libmpv source entry: $($entry.Name)"
        }
        if (!$entry.Length -or (Get-FileHash -InputStream $entry.DataStream).Hash -ne $expected[$entry.Name]) {
            throw "SHA-256 mismatch for $($entry.Name). Rebuild the native dependencies."
        }
        $null = $expected.Remove($entry.Name)
    }
} finally {
    if ($reader) { $reader.Dispose() }
    if ($gzip) { $gzip.Dispose() }
    $stream.Dispose()
}
if ($expected.Count) { throw "Missing libmpv source entries: $($expected.Keys -join ', ')" }
Write-Host "Verified the build recipe and $($catalog.sources.Count) source archives for mpv $($mpv.version)."
