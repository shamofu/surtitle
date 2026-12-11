# Use the Windows OLE file-drop protocol used by Explorer. The driver is the
# drag source; the receiving drop target and the imported files are real.
function Send-UiFileDrop {
    param([string[]]$Files)
    $window = Get-AppWindow
    Set-UiForeground $window
    $anchor = Wait-UiState {
        (Find-Ui -Id library-your-data) ?? (Find-Ui -Id library-more)
    } 'a visible Library toolbar drop target'
    $point = $anchor.GetClickablePoint()
    $hit = [Windows.Automation.AutomationElement]::FromPoint($point)
    if ($hit.Current.ProcessId -ne $script:UiApp.Id) { throw 'Library is not visible for the drop.' }
    $info = [Diagnostics.ProcessStartInfo]::new((Get-Process -Id $PID).Path)
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardError = $true
    foreach ($arg in @('-NoProfile', '-STA', '-File', (Join-Path $PSScriptRoot '../file-drop-source.ps1'),
            $script:UiApp.Id, [int]$point.X, [int]$point.Y) + $Files) {
        $info.ArgumentList.Add([string]$arg)
    }
    $process = [Diagnostics.Process]::Start($info)
    try {
        $errors = $process.StandardError.ReadToEndAsync()
        if (!$process.WaitForExit(20000)) {
            $process.Kill($true)
            $null = $process.WaitForExit(5000)
            throw 'The Windows OLE drag source timed out.'
        }
        if ($process.ExitCode -ne 0) { throw $errors.GetAwaiter().GetResult() }
    } finally {
        $process.Dispose()
    }
}

Click-Ui -Id nav-library
$dropped = Join-Path $script:ProfileDir 'Dropped 日本語 recording.mp4'
$repaired = Join-Path $script:ProfileDir 'Repaired 日本語 recording.mp4'
Copy-Item -LiteralPath $script:FixtureVideo -Destination $dropped
[IO.File]::WriteAllBytes($repaired, [byte[]]::new(0))
Send-UiFileDrop @($dropped)
$null = Wait-Ui -Id play-toggle -Name Play -Enabled
Set-UiForeground (Get-AppWindow)
Send-UiKeys '{ESC}'
Send-UiKeys ' '
$null = Wait-Ui -Id play-toggle -Name Pause
Send-UiKeys ' '
$null = Wait-Ui -Id play-toggle -Name Play
Send-UiKeys '{RIGHT}'
$null = Wait-UiState {
    $slider = Find-Ui -Name 'Playback position' -Type Slider
    if ($slider) {
        $range = $slider.GetCurrentPattern([Windows.Automation.RangeValuePattern]::Pattern).Current
        return $range.Value -gt ($range.Maximum / 3)
    }
} 'keyboard seek advanced by five seconds'
Send-UiKeys 'f'
Wait-UiGone -Id nav-library
Send-UiKeys '{ESC}'
$null = Wait-Ui -Id nav-library
Click-Ui -Id nav-library
$original = Wait-Ui -Name ([IO.Path]::GetFileNameWithoutExtension($dropped)) -Type Button
$originalId = $original.Current.AutomationId

# Clear the completed import rows so the next drop re-validates the existing
# file against the library. Only the empty file should need a retry.
if (!(Find-Ui -Id library-add-media)) { Click-Ui -Id library-more }
Click-Ui -Id library-add-media
Click-Ui -Id import-clear
Wait-UiGone -Id 'import-remove-*'
Click-Ui -Id import-close
Wait-UiGone -Id import-close
Send-UiFileDrop @($dropped, $repaired)
$null = Wait-Ui -Id 'import-status-*' -Name 'Already in library*' -LikeName
$failed = Wait-Ui -Id 'import-status-*' -Name '*The file is empty*' -LikeName
$failedId = $failed.Current.AutomationId
Copy-Item -LiteralPath $script:FixtureVideo -Destination $repaired -Force
Click-Ui -Id import-retry -Enabled
$null = Wait-Ui -Id $failedId -Name Added
Click-Ui -Id import-close
Wait-UiGone -Id import-close
$null = Wait-Ui -Id $originalId -Name ([IO.Path]::GetFileNameWithoutExtension($dropped))
$restoredRow = Wait-Ui -Name ([IO.Path]::GetFileNameWithoutExtension($repaired)) -Type Button
$rowId = $restoredRow.Current.AutomationId
Click-Ui -Id ('manage-media-' + $rowId.Substring('study-'.Length))
Click-Ui -Id remove-media
Click-Ui -Id confirm-media-change
$null = Wait-UiState {
    $remove = Find-Ui -Id remove-media
    $close = Find-Ui -Id close-media -Enabled
    $remove -and !$remove.Current.IsEnabled -and $close
} 'media removal to finish'
Click-Ui -Id close-media -Enabled
Wait-UiGone -Id $rowId
$null = Wait-Ui -Id $originalId
if (!(Test-Path -LiteralPath $repaired -PathType Leaf)) {
    throw 'Removing the library entry also removed its source file.'
}
