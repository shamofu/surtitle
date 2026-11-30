[CmdletBinding()]
param(
    [string]$Scenario = '*'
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

function Save-UiFailureEvidence {
    if (!$script:UiApp -or $script:UiApp.HasExited) { return }
    $window = Get-AppWindow
    if (!$window) { return }
    $fileDialog = Get-FileDialog
    if ($fileDialog) {
        # OS dialogs can show the runner's unrelated recently used files.
        $fileDialog.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition) |
            Where-Object { $_.Current.ControlType.ProgrammaticName -in 'ControlType.Edit','ControlType.ComboBox','ControlType.SplitButton','ControlType.Button' } |
            ForEach-Object { "$($_.Current.ControlType.ProgrammaticName) $($_.Current.AutomationId) | enabled=$($_.Current.IsEnabled)" } |
            Set-Content (Join-Path $script:EvidenceDir 'window.txt')
        return
    }
    $candidates = [Collections.Generic.List[Windows.Automation.AutomationElement]]::new()
    $candidates.Add($window)
    if ([SurtitleUiDesktop]::ForegroundPid() -eq $script:UiApp.Id) {
        $foreground = [SurtitleUiDesktop]::GetForegroundWindow()
        $active = [Windows.Automation.AutomationElement]::FromHandle($foreground)
        if ($active) { $candidates.Add($active) }
    }
    $isWindow = [Windows.Automation.PropertyCondition]::new(
        [Windows.Automation.AutomationElement]::ControlTypeProperty, [Windows.Automation.ControlType]::Window)
    foreach ($topLevel in Get-AppWindows) {
        foreach ($owned in $topLevel.FindAll([Windows.Automation.TreeScope]::Subtree, $isWindow)) {
            $candidates.Add($owned)
        }
    }
    $seen = [Collections.Generic.HashSet[int]]::new()
    foreach ($candidate in $candidates) {
        $c = $candidate.Current
        # Only named GPUI windows of the owned fixture, never Explorer, IME
        # popups or common dialogs. Keep one main and at most two dialog crops.
        if ($c.ProcessId -ne $script:UiApp.Id -or $c.Name -notmatch '^Surtitle(?:$| · )' -or
            ![SurtitleUiDesktop]::IsWindowVisible([IntPtr]$c.NativeWindowHandle) -or !$seen.Add($c.NativeWindowHandle)) { continue }
        $stem = if ($seen.Count -eq 1) { 'window' } else { "dialog-$($seen.Count - 1)" }
        Save-UiWindowSnapshot $candidate $stem
        if ($seen.Count -ge 3) { break }
    }
}

function Save-UiWindowSnapshot($Window, [string]$Stem) {
    $controls = $window.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition)
    & {
        "Window: $($window.Current.Name)"
        foreach ($element in $controls) {
            $c = $element.Current
            if ($c.IsPassword -or $c.ControlType.ProgrammaticName -eq 'ControlType.Edit') {
                "$($c.ControlType.ProgrammaticName) $($c.AutomationId)"
            } else {
                "$($c.ControlType.ProgrammaticName) $($c.AutomationId) | $($c.Name)"
            }
        }
    } | Set-Content -LiteralPath (Join-Path $script:EvidenceDir "$Stem.txt")
    $size = $window.Current.BoundingRectangle
    if ($size.Width -le 0 -or $size.Height -le 0 -or $size.Width -gt 8192 -or $size.Height -gt 8192) { return }
    $bitmap = [Drawing.Bitmap]::new([int]$size.Width, [int]$size.Height)
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    $dc = $graphics.GetHdc()
    try {
        if ([SurtitleUiDesktop]::PrintWindow([IntPtr]$window.Current.NativeWindowHandle, $dc, 2)) {
            $graphics.ReleaseHdc($dc)
            $dc = [IntPtr]::Zero
            $bitmap.Save((Join-Path $script:EvidenceDir "$Stem.png"), [Drawing.Imaging.ImageFormat]::Png)
        }
    } finally {
        if ($dc -ne [IntPtr]::Zero) { $graphics.ReleaseHdc($dc) }
        $graphics.Dispose()
        $bitmap.Dispose()
    }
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
    foreach ($dll in 'mpv-2.dll', 'onnxruntime.dll') {
        if (!(Test-Path -LiteralPath (Join-Path $repo "work/resources/native/$dll"))) { throw "Missing native dependency $dll. Run native-prepare.ps1 -WithDevModel." }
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
} catch {
    Write-Warning "Native scenario failed during '$script:StepName'. Evidence: $script:EvidenceDir"
    try { Save-UiFailureEvidence } catch { Write-Warning "Could not capture window: $_" }
    throw
} finally {
    if ($script:UiApp -and !$script:UiApp.HasExited) {
        # A failing dialog may still be modal. Terminate only this owned process tree.
        $script:UiApp.Kill($true)
        $null = $script:UiApp.WaitForExit(10000)
    }
    if ($script:UiExe -and (Test-Path -LiteralPath $script:UiExe)) {
        Remove-Item -LiteralPath $script:UiExe
    }
    ConvertTo-Json -InputObject ($script:Results.ToArray()) | Set-Content -LiteralPath (Join-Path $script:EvidenceDir 'scenarios.json')
    Pop-Location
}
