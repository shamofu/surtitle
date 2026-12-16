$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'driver.ps1')
$script:UiApp = Get-Process -Id $PID

$value = [pscustomobject]@{ Current = [pscustomobject]@{ Value = 'surtitle.srt' } }
$destination = 'C:\exports\lesson.srt'
$null = Wait-UiState {
    $current = $value.Current.Value
    if ($current -eq 'surtitle.srt') { $value.Current.Value = $destination }
    $current -ceq $destination
} 'the updated file name on a later poll' 2
Write-Output 'Native UI driver polling test passed.'

Add-Type -AssemblyName WindowsBase
. (Join-Path $PSScriptRoot 'compositor.ps1')

function Test-CompositorOverlayPoints {
    $viewport = [Windows.Rect]::new(103, 109, 556, 290)
    $preview = [Windows.Rect]::new(303, 89, 116, 36)
    $point = Get-UiCompositorOverlayPoint $preview $viewport
    if ($point.X -ne 361 -or $point.Y -ne 117) {
        throw "Expected Preview next over the video at (361,117) in the 1022 x 719 fixture, got ($($point.X),$($point.Y))."
    }

    $child = [Windows.Rect]::new(123, 109, 516, 290)
    $edge = [Windows.Rect]::new(103, 154, 32, 36)
    $point = Get-UiCompositorOverlayPoint $edge $viewport $child
    if ($point.X -ne 129 -or $point.Y -ne 172) {
        throw "Expected the 12-pixel strip inside the child at (129,172), got ($($point.X),$($point.Y))."
    }
    $point = Get-UiCompositorOverlayPoint $edge
    if ($point.X -ne 119 -or $point.Y -ne 172) { throw 'A modal button must keep its own center.' }

    foreach ($bounds in [Windows.Rect]::new(103, 154, 31, 36), [Windows.Rect]::new(303, 84, 116, 36),
                        [Windows.Rect]::new(103, 154, 16, 36)) {
        try {
            $null = Get-UiCompositorOverlayPoint $bounds $viewport $child
            throw "Accepted insufficient video overlap for $bounds."
        } catch {
            if ($_.Exception.Message -notlike '*must be an interactive overlay over the video*') { throw }
        }
    }
}

Test-CompositorOverlayPoints
Write-Output 'Compositor overlay point tests passed.'

function New-CompositorImage([string]$Name, [Drawing.Color]$Background, [int]$Bars = 0, [switch]$BlackViewport) {
    $path = Join-Path $fixture.FullName "$Name.png"
    $bitmap = [Drawing.Bitmap]::new(160, 160)
    try {
        $graphics = [Drawing.Graphics]::FromImage($bitmap)
        try {
            $graphics.Clear($Background)
            if ($BlackViewport) { $graphics.FillRectangle([Drawing.Brushes]::Black, 16, 16, 128, 128) }
            $colors = [Drawing.Brushes]::Red, [Drawing.Brushes]::Lime, [Drawing.Brushes]::Blue, [Drawing.Brushes]::Yellow
            for ($i = 0; $i -lt $Bars; $i++) {
                $graphics.FillRectangle($colors[$i], (16 + 32 * $i), 16, 32, 128)
            }
        } finally { $graphics.Dispose() }
        $bitmap.Save($path, [Drawing.Imaging.ImageFormat]::Png)
    } finally { $bitmap.Dispose() }
    return $path
}

function Test-CompositorCaptures {
    if ([SurtitleCompositorProbe]::IsVideoColor(60, 16, 40) -or
        ![SurtitleCompositorProbe]::IsVideoColor(40, 61, 16)) {
        throw 'The video color threshold must include an RGB spread of 45 and exclude 44.'
    }
    $origin = [Windows.Point]::new(200, 100)
    $viewport = [Windows.Rect]::new(216, 116, 128, 128)
    $black = New-CompositorImage black Black
    $gray = New-CompositorImage gray Gray
    $outside = New-CompositorImage outside Blue -BlackViewport
    $quarter = New-CompositorImage quarter Black 1
    $bars = New-CompositorImage bars Black 4
    foreach ($image in $black, $gray, $outside) {
        $result = Measure-UiVideoViewport $origin $viewport $image
        if ($result.Rendered -or $result.Colored -ne 0 -or $result.SampleCount -ne 256) {
            throw "Unexpected video samples in $image."
        }
    }
    $result = Measure-UiVideoViewport $origin $viewport $quarter
    if (!$result.Rendered -or $result.Colored -ne 64 -or $result.Ratio -ne 0.25) {
        throw 'Exactly 64 colored samples at 25% must qualify.'
    }
    $small = Measure-UiVideoViewport $origin ([Windows.Rect]::new(216, 116, 56, 72)) $bars
    if ($small.Rendered -or $small.Colored -ne 63) { throw '63 colored samples must not qualify.' }
    $clipped = Measure-UiVideoViewport $origin ([Windows.Rect]::new(192, 92, 176, 176)) $quarter
    if ($clipped.Rendered -or $clipped.SampleCount -ne 400 -or $clipped.Colored -ne 64) {
        throw 'The clipped viewport has 64 colored samples but less than 25% coverage.'
    }

    $captures = @{ Attempts = 0 }
    function Save-UiCompositorImage([IntPtr]$Handle, [string]$Stem) {
        $captures.Attempts++
        $source = if ($Stem -eq 'dynamic-texture-before' -and $captures.Attempts -gt 1) { $bars } else { $black }
        $path = Join-Path $fixture.FullName "$Stem.png"
        Copy-Item -LiteralPath $source -Destination $path -Force
        return $path
    }
    $hwnd = [IntPtr]::Zero
    $before = Wait-UiCompositorVideoImage $hwnd $origin $viewport 'dynamic-texture' -Seconds 2
    if ($captures.Attempts -ne 2 -or $before -isnot [string] -or
        $before -ne (Join-Path $fixture.FullName 'dynamic-texture-before.png')) {
        throw 'Expected the first rendered capture after one black frame.'
    }
    try {
        $null = Wait-UiCompositorVideoImage $hwnd $origin $viewport 'child-video' -Seconds 0
        throw 'An all-black sequence did not time out.'
    } catch {
        if ($_.Exception.Message -notlike '*child-video*colored 0/256*%*') { throw }
    }
    $last = Join-Path $fixture.FullName 'child-video-before.png'
    if ((Get-FileHash -LiteralPath $last).Hash -ne (Get-FileHash -LiteralPath $black).Hash) {
        throw 'The timeout did not preserve the last capture.'
    }

    $sample = [Windows.Rect]::new(216, 116, 24, 24)
    Assert-UiVideoCoveredAndRestored 'covered' $hwnd $origin $sample $before $gray $bars
    foreach ($pair in @($bars, $bars), @($gray, $gray)) {
        try {
            Assert-UiVideoCoveredAndRestored 'invalid' $hwnd $origin $sample $before $pair[0] $pair[1]
            throw 'Uncovered or unrestored video was accepted.'
        } catch {
            if ($_.Exception.Message -notlike '*do not prove video was covered and restored*') { throw }
        }
    }
}

$fixture = [IO.Directory]::CreateTempSubdirectory('surtitle-compositor-')
try {
    Test-CompositorCaptures
    Write-Output 'Compositor capture tests passed.'
} finally {
    foreach ($file in $fixture.GetFiles()) { $file.Delete() }
    $fixture.Delete()
}
