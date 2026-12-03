[CmdletBinding()]
param(
    [string]$Scenario = '*',
    [string]$ResourceDir,
    [switch]$JapaneseIme
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if (!$IsWindows -or ![Environment]::UserInteractive -or [Diagnostics.Process]::GetCurrentProcess().SessionId -eq 0) {
    throw 'Native UI tests require an interactive Windows desktop.'
}
if ([Threading.Thread]::CurrentThread.ApartmentState -ne 'STA') { throw 'Run pwsh -STA -File native/windows/ui-e2e.ps1.' }
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
. (Join-Path $PSScriptRoot 'ui-e2e/driver.ps1')
$runId = [Guid]::NewGuid().ToString('N')
$runDirectory = Join-Path $repo "work/ui-e2e/$runId"
$script:EvidenceDir = Join-Path $repo "work/test-results/ui-e2e/$runId"
$script:ProfileDir = Join-Path $runDirectory 'learning-profile'
$script:MainTitle = '日本語 & CI lesson'
$script:FixtureVideo = Join-Path $runDirectory "$script:MainTitle.mp4"
$script:FixtureSecond = Join-Path $runDirectory 'Second lesson.mp4'
$script:UiApp = $null
$script:StepName = 'startup'
$script:Results = [Collections.Generic.List[object]]::new()
$failure = $null
$null = New-Item -ItemType Directory -Path $runDirectory, $script:EvidenceDir

function Start-UiApp {
    param([string]$AiScenario = 'success')
    $null = [IO.Directory]::CreateDirectory($script:ProfileDir)
    $info = [Diagnostics.ProcessStartInfo]::new($script:UiExe)
    $info.UseShellExecute = $false
    $info.WorkingDirectory = $repo
    $localData = Join-Path $runDirectory 'local-app-data'
    $null = [IO.Directory]::CreateDirectory($localData)
    $info.Environment['LOCALAPPDATA'] = $localData
    $info.Environment['SURTITLE_E2E_DATA_DIR'] = $script:ProfileDir
    $info.Environment['SURTITLE_E2E_RESOURCE_DIR'] = $ResourceDir
    $info.Environment['SURTITLE_E2E_AI_SCENARIO'] = $AiScenario
    $info.Environment['SURTITLE_TEST_FFMPEG'] = $script:TestFfmpeg
    foreach ($name in 'SURTITLE_E2E_AI_RECOVERY', 'SURTITLE_E2E_TRANSCRIPT_REVIEW', 'SURTITLE_E2E_REAL_RENDERER') {
        $null = $info.Environment.Remove($name)
    }
    $script:UiApp = [Diagnostics.Process]::Start($info)
    $window = Wait-UiState { Get-AppWindow } 'the native Surtitle window' 60
    $null = Wait-Ui -Id 'nav-library' -Enabled
    # A cold start/restart is complete when the real controls are available.
    # Windows may reject foreground activation while another app has focus;
    # UIA Invoke/Value remain usable. Physical input validates its own target.
    $null = [SurtitleUiDesktop]::Activate([IntPtr]$window.Current.NativeWindowHandle)
}

function Stop-UiApp {
    if (!$script:UiApp -or $script:UiApp.HasExited) { return }
    # GPUI removes a closing dialog's controls before Windows destroys its
    # HWND and enables the parent. Process.MainWindowHandle may be stale.
    $main = Wait-UiState {
        $root = Get-AppWindow
        if ($root) {
            $handle = [IntPtr]$root.Current.NativeWindowHandle
            if ([SurtitleUiDesktop]::IsWindowEnabled($handle)) { return $handle }
        }
    } 'the native Surtitle main window to accept Close'
    if (![SurtitleUiDesktop]::PostMessage($main, 0x0010, [UIntPtr]::Zero, [IntPtr]::Zero)) {
        throw 'Windows could not deliver Close to the Surtitle main window.'
    }
    if (!$script:UiApp.WaitForExit(25000)) {
        throw 'Surtitle did not exit after a Close request to its enabled main window.'
    }
    if ($script:UiApp.ExitCode -ne 0) { throw "Surtitle exited with code $($script:UiApp.ExitCode)." }
}

function Restart-UiApp {
    param([string]$AiScenario = 'success')
    Stop-UiApp
    Start-UiApp -AiScenario $AiScenario
}

function Invoke-UiCaptureProcess([Diagnostics.ProcessStartInfo]$Info) {
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $capture = [Diagnostics.Process]::Start($info)
    try {
        if (!$capture.WaitForExit(10000)) {
            $capture.Kill($true)
            $capture.WaitForExit()
            throw 'Window capture exceeded 10 seconds.'
        }
        if ($capture.ExitCode -ne 0) {
            throw "Window capture exited with code $($capture.ExitCode)."
        }
    } finally {
        $capture.Dispose()
    }
}

function Invoke-UiWindowCapture([long]$CandidateWindowHandle = 0) {
    if (!$script:UiApp -or $script:UiApp.HasExited) { throw 'The fixture has exited.' }
    # A stalled UIA provider or PrintWindow can block a thread indefinitely.
    $info = [Diagnostics.ProcessStartInfo]::new((Join-Path $PSHOME 'pwsh.exe'))
    foreach ($arg in @('-NoProfile', '-NonInteractive', '-STA', '-File',
        (Join-Path $PSScriptRoot 'ui-e2e/capture-failure.ps1'),
        $script:UiApp.Id, $script:UiExe, $script:EvidenceDir, $CandidateWindowHandle)) {
        $info.ArgumentList.Add([string]$arg)
    }
    Invoke-UiCaptureProcess $info
}

function Assert-UiCandidatePixels([string]$Path, [int]$Width, [int]$Height) {
    $image = [Drawing.Bitmap]::new($Path)
    try {
        if ($image.Width -ne $Width -or $image.Height -ne $Height) {
            throw "Image size $($image.Width)x$($image.Height) differs from the fixture client size ${Width}x${Height}."
        }
        # A successful encoder exit can still produce a black or empty surface.
        $background = $image.GetPixel([int]($image.Width / 2), [int]($image.Height / 2)).ToArgb() -band 0xffffff
        for ($y = 1; $y -lt 32; $y++) {
            for ($x = 1; $x -lt 32; $x++) {
                $color = $image.GetPixel([int]($image.Width * $x / 32), [int]($image.Height * $y / 32))
                if (($color.ToArgb() -band 0xffffff) -ne $background) { return }
            }
        }
        throw 'Window capture returned a uniformly colored candidate image.'
    } finally {
        $image.Dispose()
    }
}

function Save-UiCandidateImage([IntPtr]$Handle, [int]$Width, [int]$Height) {
    $ownerId = 0
    $null = [SurtitleUiDesktop]::GetWindowThreadProcessId($handle, [ref]$ownerId)
    if ($handle -eq [IntPtr]::Zero -or $ownerId -ne $script:UiApp.Id -or
        $script:UiApp.Path -ne $script:UiExe -or ![SurtitleUiDesktop]::IsWindowVisible($handle)) {
        throw 'The fixture main window is unavailable for candidate capture.'
    }
    $path = Join-Path $script:EvidenceDir 'candidate-before-save.png'
    # Windows Graphics Capture reads the composed client surface of this HWND
    # directly, without asking the app's UI thread to paint or collecting other windows.
    $info = [Diagnostics.ProcessStartInfo]::new($script:TestFfmpeg)
    $filter = "gfxcapture=hwnd=$($handle.ToInt64()):capture_cursor=0,hwdownload,format=bgra,format=rgb24"
    foreach ($arg in @('-nostdin', '-hide_banner', '-loglevel', 'error', '-y',
        '-filter_complex', $filter, '-frames:v', '1', '-update', '1', $path)) {
        $info.ArgumentList.Add($arg)
    }
    try {
        Invoke-UiCaptureProcess $info
        Assert-UiCandidatePixels $path $Width $Height
        return 'Windows Graphics Capture'
    } catch {
        # Some local FFmpeg builds omit gfxcapture. Keep the fallback window-only.
        Write-Warning "Windows Graphics Capture failed: $_ Using PrintWindow for the fixture client."
        Invoke-UiWindowCapture $handle.ToInt64()
        Assert-UiCandidatePixels $path $Width $Height
        return 'PrintWindow'
    }
}

function Save-UiScenarioResults {
    ConvertTo-Json -InputObject ($script:Results.ToArray()) |
        Set-Content -LiteralPath (Join-Path $script:EvidenceDir 'scenarios.json')
}

function Invoke-UiStory([string]$Name, [scriptblock]$Run) {
    $script:StepName = $Name
    Write-Host "Running native scenario: $Name"
    $timer = [Diagnostics.Stopwatch]::StartNew()
    try {
        & $Run
        $status = 'passed'
    } catch {
        $status = 'failed'
        throw
    } finally {
        $script:Results.Add([pscustomobject]@{ scenario = $Name; status = $status; seconds = $timer.Elapsed.TotalSeconds })
    }
}

function Save-CandidateStoreEvidence {
    $probe = @'
import json, os, pathlib, sqlite3, stat, sys

profile = pathlib.Path(sys.argv[1])
uri = (profile / "data-v1" / "learning.sqlite").as_uri() + "?mode=ro"
with sqlite3.connect(uri, uri=True, timeout=1) as db:
    db.execute("BEGIN")
    candidates = db.execute(
        "SELECT count(*) FROM editor_drafts WHERE kind='phrase' AND source_key LIKE 'capture:%'"
    ).fetchone()[0]
    card_count = db.execute("SELECT count(*) FROM cards").fetchone()[0]
    audio = db.execute(
        "SELECT cards.id, json_extract(example.value, '$.audioPath') "
        "FROM cards, json_each(cards.data, '$.examples') AS example"
    ).fetchall()

# Enumerate only files in the fixture's clip directory. A stored path is comparison data.
directory = profile / "card-audio"
clips = set()
if os.path.lexists(directory) and not (directory.lstat().st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT):
    with os.scandir(directory) as entries:
        clips = {pathlib.Path(entry.path) for entry in entries
                 if entry.name.lower().endswith(".wav") and entry.is_file(follow_symlinks=False)}
cards_with_clip = {card_id for card_id, path in audio if path and pathlib.Path(path) in clips}
print(json.dumps({"candidateCount": candidates, "cardCount": card_count,
                  "cardsWithClip": len(cards_with_clip)}))
'@
    $result = & python -c $probe $script:ProfileDir
    if ($LASTEXITCODE -ne 0) { throw 'Could not read the candidate store.' }
    $path = Join-Path $script:EvidenceDir 'candidate-save-state.json'
    $result | Set-Content -LiteralPath $path -Encoding utf8
    Write-Host "Candidate store after save failure: $result"
}

function Assert-UiSendCount([int]$Approved, [int]$Sends) {
    # Read-only independent observation after interacting with the actual button.
    # No jobs, approvals or cues are inserted by the driver.
    $probe = @'
import pathlib, sqlite3, sys
path = pathlib.Path(sys.argv[1], "data-v1", "ai-usage.sqlite").as_uri() + "?mode=ro"
with sqlite3.connect(path, uri=True) as db:
    approved = db.execute("SELECT COUNT(*) FROM ai_jobs WHERE approved_at_ms IS NOT NULL").fetchone()[0]
    sends = db.execute("SELECT COUNT(*) FROM ai_attempts WHERE dispatched_at_ms IS NOT NULL").fetchone()[0]
    if (approved, sends) != tuple(map(int, sys.argv[2:])):
        sys.exit(f"Expected approvals/sends {sys.argv[2:]}, observed {approved}/{sends}")
'@
    & python -c $probe $script:ProfileDir $Approved $Sends
}

Push-Location $repo
try {
    $script:TestFfmpeg = if ($env:SURTITLE_TEST_FFMPEG) {
        (Resolve-Path -LiteralPath $env:SURTITLE_TEST_FFMPEG).Path
    } else {
        (Get-Command ffmpeg.exe -ErrorAction Stop).Source
    }
    if (!$ResourceDir) { $ResourceDir = Join-Path $repo 'work/resources' }
    $ResourceDir = (Resolve-Path -LiteralPath $ResourceDir).Path
    foreach ($dll in 'mpv-2.dll', 'onnxruntime.dll') {
        if (!(Test-Path -LiteralPath (Join-Path $ResourceDir "native/$dll"))) { throw "Missing native dependency $dll. Run native-prepare.ps1 -WithDevModel." }
    }
    & cargo build --locked -p surtitle --features e2e-test
    $script:UiExe = Join-Path $runDirectory 'surtitle-ui-test.exe'
    Copy-Item -LiteralPath (Join-Path $repo 'work/target/debug/surtitle.exe') -Destination $script:UiExe
    $embedded = Join-Path $runDirectory 'embedded.srt'
    [IO.File]::WriteAllText($embedded, "1`r`n00:00:00,100 --> 00:00:01,500`r`nEmbedded fixture line.`r`n")
    $ffmpegArgs = @(
        '-hide_banner', '-loglevel', 'error', '-nostdin',
        '-f', 'lavfi', '-i', 'testsrc2=size=320x180:rate=12',
        '-f', 'lavfi', '-i', 'sine=frequency=300:sample_rate=16000',
        '-f', 'lavfi', '-i', 'sine=frequency=600:sample_rate=16000',
        '-i', $embedded, '-t', '12', '-map', '0:v', '-map', '1:a', '-map', '2:a', '-map', '3:s',
        '-c:v', 'mpeg4', '-q:v', '6', '-c:a', 'aac', '-c:s', 'mov_text',
        '-disposition:a:0', 'default', '-disposition:a:1', '0', '-disposition:s:0', '0', $script:FixtureVideo
    )
    & $script:TestFfmpeg @ffmpegArgs
    Copy-Item -LiteralPath $script:FixtureVideo -Destination $script:FixtureSecond

    $supplemental = @(Get-ChildItem -Path (Join-Path $PSScriptRoot 'ui-e2e/scenarios/*.ps1') -File | Sort-Object Name)
    if ($Scenario -in 'core', 'multi', 'faults') {
        $supplemental = @()
    } elseif (!$supplemental.Count) {
        throw 'No native scenarios were discovered.'
    } elseif ($Scenario -ne '*') {
        $through = [Array]::IndexOf([string[]]$supplemental.BaseName, $Scenario)
        if ($through -lt 0) { throw "Unknown native scenario '$Scenario'." }
        $supplemental = @($supplemental[0..$through])
    }
    . (Join-Path $PSScriptRoot 'ui-e2e/import-and-transcribe.ps1')
    if ($Scenario -notin 'multi', 'faults') {
        Start-UiApp
        Invoke-UiStory 'select-register-transcribe-and-save' { Test-UiTranscription }
        foreach ($file in $supplemental) {
            Invoke-UiStory $file.BaseName { . $file.FullName }
        }
        Stop-UiApp
    }
    if ($Scenario -in '*', 'core', 'multi') {
        $script:ProfileDir = Join-Path $runDirectory 'multi-import-profile'
        Start-UiApp
        Invoke-UiStory 'multi-file-registration-and-persistence' { Test-UiMultiImport }
        Stop-UiApp
    }
    if ($Scenario -in '*', 'faults') {
        . (Join-Path $PSScriptRoot 'ui-e2e/fault-recovery.ps1')
        $script:ProfileDir = Join-Path $runDirectory 'fault-profile'
        Invoke-UiStory 'ai-fault-recovery' { Test-UiFaultRecovery }
        Stop-UiApp
    }
    Save-UiScenarioResults
} catch {
    $failure = [ordered]@{
        scenario = $script:StepName
        message = $_.Exception.Message
        script = $_.InvocationInfo.ScriptName
        line = $_.InvocationInfo.ScriptLineNumber
        stack = $_.ScriptStackTrace
    }
    Write-Warning "Native scenario '$script:StepName' failed: $($failure.message)`n$($failure.stack)"
    try {
        $failure | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $script:EvidenceDir 'failure.json')
        Save-UiScenarioResults
    } catch {
        Write-Warning "Could not write failure details: $_"
    }
    try { Invoke-UiWindowCapture } catch { Write-Warning "Could not capture window: $_" }
    throw
} finally {
    try {
        if ($script:UiApp -and !$script:UiApp.HasExited) {
            # A failing dialog may still be modal. Terminate only this owned process tree.
            $script:UiApp.Kill($true)
            $null = $script:UiApp.WaitForExit(10000)
        }
        if ($script:UiExe -and (Test-Path -LiteralPath $script:UiExe)) {
            Remove-Item -LiteralPath $script:UiExe
        }
    } catch {
        if (!$failure) { throw }
        Write-Warning "Could not clean up the UI fixture: $_"
    } finally {
        Pop-Location
    }
}
