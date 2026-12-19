[CmdletBinding()]
param(
    [Parameter(Mandatory, Position = 0)]
    [ValidateSet('doctor', 'launch', 'click', 'wait', 'wait-gone', 'set-text', 'keys', 'file-dialog', 'snapshot', 'db', 'cleanup')]
    [string]$Action,

    [string]$Session,
    [string]$RunId,
    [string]$AiScenario = 'success',
    [string]$ResourceDir,
    [switch]$SeedFixture,
    [switch]$GenerateVideo,
    [switch]$Hold,

    [string]$Id,
    [string]$Name,
    [string]$Type,
    [switch]$LikeName,
    [switch]$Enabled,
    [switch]$Physical,
    [string]$ViewportId,
    [int]$Seconds = 25,

    [string]$Text,
    [string]$Keys,
    [string[]]$Paths,
    [switch]$Cancel,
    [switch]$Save,

    [string]$Out,
    [switch]$KeepScratch
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../../..'))
$driverScript = Join-Path $repo 'native/windows/ui-e2e/driver.ps1'

function Assert-InteractiveWindowsDesktop {
    if (!$IsWindows -or ![Environment]::UserInteractive -or [Diagnostics.Process]::GetCurrentProcess().SessionId -eq 0) {
        throw 'Surtitle UI verification requires an interactive Windows x64 desktop.'
    }
    if ([Threading.Thread]::CurrentThread.ApartmentState -ne 'STA') {
        throw 'Run this script with pwsh -NoProfile -STA.'
    }
}

function Resolve-FfmpegPath {
    if ($env:SURTITLE_TEST_FFMPEG) {
        $resolved = (Resolve-Path -LiteralPath $env:SURTITLE_TEST_FFMPEG).Path
        $ffprobe = Join-Path ([IO.Path]::GetDirectoryName($resolved)) 'ffprobe.exe'
        if (!(Test-Path -LiteralPath $ffprobe -PathType Leaf)) {
            throw "Missing sibling ffprobe.exe beside SURTITLE_TEST_FFMPEG ($resolved)."
        }
        return $resolved
    }
    $cmd = Get-Command ffmpeg.exe -ErrorAction SilentlyContinue
    if (!$cmd) { return $null }
    $ffprobe = Join-Path ([IO.Path]::GetDirectoryName($cmd.Source)) 'ffprobe.exe'
    if (!(Test-Path -LiteralPath $ffprobe -PathType Leaf)) { return $null }
    return $cmd.Source
}

function Remove-VerifyScratch([string]$Directory) {
    $root = [IO.Path]::GetFullPath((Join-Path $repo 'work/verify'))
    $target = [IO.Path]::GetFullPath($Directory)
    if ([IO.Path]::GetDirectoryName($target) -ne $root -or (Get-Item -LiteralPath $target).LinkType) {
        throw "Refusing to remove a directory that is not a run under work/verify: $target"
    }
    Remove-Item -LiteralPath $target -Recurse -Force
}

function Read-SessionFile([string]$Path) {
    if (!$Path) { throw 'Pass -Session <path-to-session.json>.' }
    $resolved = (Resolve-Path -LiteralPath $Path).Path
    $data = Get-Content -LiteralPath $resolved -Raw -Encoding utf8 | ConvertFrom-Json
    return [pscustomobject]@{ path = $resolved; data = $data }
}

function Bind-SessionProcess($SessionData) {
    $proc = Get-Process -Id ([int]$SessionData.pid) -ErrorAction Stop
    if ($proc.HasExited) { throw "Owned Surtitle process $($SessionData.pid) has exited." }
    if ($proc.Path -cne $SessionData.exePath) {
        throw "PID $($SessionData.pid) executable '$($proc.Path)' does not match session executable '$($SessionData.exePath)'."
    }
    $script:UiApp = $proc
    $script:UiExe = $SessionData.exePath
    $script:ProfileDir = $SessionData.profileDir
    $script:EvidenceDir = $SessionData.evidenceDir
}

function Read-StoreState([string]$ProfileDir) {
    $probe = @'
import json, os, pathlib, sqlite3, stat, sys

profile = pathlib.Path(sys.argv[1])
result = {
    "profileDir": str(profile),
    "learningDbExists": False,
    "aiUsageDbExists": False,
    "preferencesExists": False,
    "mediaCount": 0,
    "segmentCount": 0,
    "candidateCount": 0,
    "cardCount": 0,
    "cardsWithClip": 0,
    "reviewCount": 0,
    "aiJobsApproved": 0,
    "aiAttemptsDispatched": 0,
    "aiAttemptsUnknown": 0,
    "preferences": None,
}

learning = profile / "data-v1" / "learning.sqlite"
if learning.is_file():
    result["learningDbExists"] = True
    uri = learning.as_uri() + "?mode=ro"
    with sqlite3.connect(uri, uri=True, timeout=2) as db:
        result["mediaCount"] = db.execute("SELECT COUNT(*) FROM media").fetchone()[0]
        result["segmentCount"] = db.execute("SELECT COUNT(*) FROM segments").fetchone()[0]
        result["candidateCount"] = db.execute(
            "SELECT COUNT(*) FROM editor_drafts WHERE kind='phrase' AND source_key LIKE 'capture:%'"
        ).fetchone()[0]
        result["cardCount"] = db.execute("SELECT COUNT(*) FROM cards").fetchone()[0]
        result["reviewCount"] = db.execute("SELECT COUNT(*) FROM reviews").fetchone()[0]
        audio = db.execute(
            "SELECT cards.id, json_extract(example.value, '$.audioPath') "
            "FROM cards, json_each(cards.data, '$.examples') AS example"
        ).fetchall()
    clip_dir = profile / "card-audio"
    clips = set()
    if os.path.lexists(clip_dir) and not (clip_dir.lstat().st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT):
        with os.scandir(clip_dir) as entries:
            clips = {
                pathlib.Path(entry.path)
                for entry in entries
                if entry.name.lower().endswith(".wav") and entry.is_file(follow_symlinks=False)
            }
    result["cardsWithClip"] = len({cid for cid, p in audio if p and pathlib.Path(p) in clips})

ai_db = profile / "data-v1" / "vertex-usage.sqlite"
if ai_db.is_file():
    result["aiUsageDbExists"] = True
    uri = ai_db.as_uri() + "?mode=ro"
    with sqlite3.connect(uri, uri=True, timeout=2) as db:
        result["aiJobsApproved"] = db.execute(
            "SELECT COUNT(*) FROM ai_jobs WHERE approved_at_ms IS NOT NULL"
        ).fetchone()[0]
        result["aiAttemptsDispatched"] = db.execute(
            "SELECT COUNT(*) FROM ai_attempts WHERE dispatched_at_ms IS NOT NULL"
        ).fetchone()[0]
        result["aiAttemptsUnknown"] = db.execute(
            "SELECT COUNT(*) FROM ai_attempts WHERE state='unknown'"
        ).fetchone()[0]

prefs = profile / "preferences.json"
if prefs.is_file():
    result["preferencesExists"] = True
    data = json.loads(prefs.read_text(encoding="utf-8"))
    settings = data.get("settings", {})
    result["preferences"] = {
        "locale": settings.get("locale"),
        "theme": settings.get("theme"),
        "motionPreference": settings.get("motionPreference"),
        "mockProfile": data.get("mock_profile"),
    }

print(json.dumps(result, indent=2))
'@
    $json = & python -c $probe $ProfileDir
    if ($LASTEXITCODE -ne 0) { throw "Could not inspect SQLite stores under $ProfileDir." }
    return ($json -join "`n")
}

function Save-UiSnapshot([string]$Stem) {
    $window = Get-AppWindow
    if (!$window) { throw 'Cannot capture snapshot because the Surtitle main window was not found.' }
    $controls = $window.FindAll(
        [Windows.Automation.TreeScope]::Descendants,
        [Windows.Automation.Condition]::TrueCondition
    )
    $uiaPath = Join-Path $script:EvidenceDir "$Stem.uia.txt"
    $lines = [Collections.Generic.List[string]]::new()
    $lines.Add("Window: $($window.Current.Name)")
    $lines.Add("ProcessId: $($script:UiApp.Id)")
    $lines.Add("CapturedUtc: $([datetime]::UtcNow.ToString('o'))")
    foreach ($element in $controls) {
        try {
            $c = $element.Current
            $typeName = $c.ControlType.ProgrammaticName
            if ($c.IsPassword -or $typeName -eq 'ControlType.Edit') {
                $lines.Add("$typeName $($c.AutomationId) | enabled=$($c.IsEnabled)")
            } else {
                $lines.Add("$typeName $($c.AutomationId) | enabled=$($c.IsEnabled) | $($c.Name)")
            }
        } catch [Windows.Automation.ElementNotAvailableException] {
        }
    }
    $lines | Set-Content -LiteralPath $uiaPath -Encoding utf8

    $pngPath = Join-Path $script:EvidenceDir "$Stem.png"
    $bounds = $window.Current.BoundingRectangle
    $w = [int][Math]::Round($bounds.Width)
    $h = [int][Math]::Round($bounds.Height)
    if ($w -le 0 -or $h -le 0 -or $w -gt 8192 -or $h -gt 8192) {
        throw "Invalid Surtitle window dimensions (${w}x${h})."
    }
    $bitmap = [Drawing.Bitmap]::new($w, $h)
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    $dc = $graphics.GetHdc()
    try {
        $ok = [SurtitleUiDesktop]::PrintWindow([IntPtr]$window.Current.NativeWindowHandle, $dc, 2)
        $graphics.ReleaseHdc($dc)
        $dc = [IntPtr]::Zero
        if (!$ok) { throw 'PrintWindow returned false for the Surtitle main window.' }
        $bitmap.Save($pngPath, [Drawing.Imaging.ImageFormat]::Png)
    } finally {
        if ($dc -ne [IntPtr]::Zero) { $graphics.ReleaseHdc($dc) }
        $graphics.Dispose()
        $bitmap.Dispose()
    }
    return [ordered]@{
        uiaPath = $uiaPath
        pngPath = $pngPath
        windowTitle = $window.Current.Name
        width = $w
        height = $h
        controlCount = $lines.Count - 3
    }
}

function New-FixtureVideo([string]$Ffmpeg, [string]$Directory, [string]$Title) {
    $embedded = Join-Path $Directory 'embedded.srt'
    [IO.File]::WriteAllText($embedded, "1`r`n00:00:00,100 --> 00:00:01,500`r`nEmbedded fixture line.`r`n")
    $video = Join-Path $Directory "$Title.mp4"
    $ffmpegArgs = @(
        '-hide_banner', '-loglevel', 'error', '-nostdin', '-y',
        '-f', 'lavfi', '-i', 'testsrc2=size=320x180:rate=12',
        '-f', 'lavfi', '-i', 'sine=frequency=300:sample_rate=16000',
        '-f', 'lavfi', '-i', 'sine=frequency=600:sample_rate=16000',
        '-i', $embedded, '-t', '12', '-map', '0:v', '-map', '1:a', '-map', '2:a', '-map', '3:s',
        '-c:v', 'mpeg4', '-q:v', '6', '-c:a', 'aac', '-c:s', 'mov_text',
        '-disposition:a:0', 'default', '-disposition:a:1', '0', '-disposition:s:0', '0', $video
    )
    & $Ffmpeg @ffmpegArgs
    if (!(Test-Path -LiteralPath $video -PathType Leaf)) {
        throw "FFmpeg did not create fixture video at $video."
    }
    return $video
}

switch ($Action) {
    'doctor' {
        $resRoot = if ($ResourceDir) { [IO.Path]::GetFullPath($ResourceDir) } else { Join-Path $repo 'work/resources' }
        $issues = [Collections.Generic.List[string]]::new()
        $interactive = $IsWindows -and [Environment]::UserInteractive -and ([Diagnostics.Process]::GetCurrentProcess().SessionId -ne 0)
        if (!$interactive) { $issues.Add('Not running in an interactive Windows desktop session.') }
        $sta = [Threading.Thread]::CurrentThread.ApartmentState -eq 'STA'
        if (!$sta) { $issues.Add('PowerShell is not running in STA mode. Pass -STA.') }

        $vcCheck = $false
        try {
            & "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File (Join-Path $repo 'native/vc-prerequisite.ps1') -CheckOnly *> $null
            $vcCheck = ($LASTEXITCODE -eq 0)
        } catch { $vcCheck = $false }
        if (!$vcCheck) { $issues.Add('Microsoft VC x64 Runtime check failed.') }

        $mpvPath = Join-Path $resRoot 'native/mpv-2.dll'
        $ortPath = Join-Path $resRoot 'native/onnxruntime.dll'
        $vadPath = Join-Path $repo 'work/native-fixtures/silero_vad.onnx'
        if (!(Test-Path -LiteralPath $mpvPath -PathType Leaf)) { $issues.Add("Missing $mpvPath. Run pwsh -File native/windows/native-prepare.ps1 -WithDevModel.") }
        if (!(Test-Path -LiteralPath $ortPath -PathType Leaf)) { $issues.Add("Missing $ortPath. Run pwsh -File native/windows/native-prepare.ps1 -WithDevModel.") }
        if (!(Test-Path -LiteralPath $vadPath -PathType Leaf)) { $issues.Add("Missing $vadPath. Run pwsh -File native/windows/native-prepare.ps1 -WithDevModel.") }

        $ffmpeg = Resolve-FfmpegPath
        if (!$ffmpeg) { $issues.Add('FFmpeg and sibling ffprobe not found. Set SURTITLE_TEST_FFMPEG or add ffmpeg.exe to PATH.') }

        $exePath = Join-Path $repo 'work/target/debug/surtitle.exe'
        $exeBuilt = Test-Path -LiteralPath $exePath -PathType Leaf
        if (!$exeBuilt) { $issues.Add("Missing $exePath. Run cargo build --locked -p surtitle --features e2e-test.") }

        $gitHead = (& git -C $repo rev-parse --short HEAD).Trim()
        $sessionStatus = $null
        if ($Session) {
            $loaded = Read-SessionFile $Session
            $s = $loaded.data
            $proc = Get-Process -Id ([int]$s.pid) -ErrorAction SilentlyContinue
            $alive = $null -ne $proc -and !$proc.HasExited -and ($proc.Path -ceq $s.exePath)
            $windowOk = $false
            $navEnabled = $false
            $responds = $false
            if ($alive) {
                . $driverScript
                $script:UiApp = $proc
                $win = Get-AppWindow
                if ($win) {
                    $windowOk = $true
                    $responds = [SurtitleUiDesktop]::RespondsToMessages([IntPtr]$win.Current.NativeWindowHandle)
                    $nav = Find-Ui -Id 'nav-library' -Enabled
                    $navEnabled = $null -ne $nav
                }
            } else {
                $issues.Add("Session PID $($s.pid) is not running or executable path mismatch.")
            }
            if ($alive -and (!$windowOk -or !$responds)) {
                $issues.Add("Session PID $($s.pid) has no responsive Surtitle main window.")
            }
            $sessionStatus = [ordered]@{
                sessionFile = $loaded.path
                runId = $s.runId
                pid = $s.pid
                alive = $alive
                windowPresent = $windowOk
                respondsToMessages = $responds
                navLibraryEnabled = $navEnabled
                profileDir = $s.profileDir
                evidenceDir = $s.evidenceDir
                aiScenario = $s.aiScenario
            }
        }

        $report = [ordered]@{
            healthy = ($issues.Count -eq 0)
            gitHead = $gitHead
            interactiveDesktop = $interactive
            staApartment = $sta
            vcRuntimeOk = $vcCheck
            resourceDir = $resRoot
            mpvDll = (Test-Path -LiteralPath $mpvPath -PathType Leaf)
            onnxruntimeDll = (Test-Path -LiteralPath $ortPath -PathType Leaf)
            sileroModel = (Test-Path -LiteralPath $vadPath -PathType Leaf)
            ffmpegPath = $ffmpeg
            e2eBinaryBuilt = $exeBuilt
            e2eBinaryPath = $exePath
            session = $sessionStatus
            issues = $issues.ToArray()
        }
        $report | ConvertTo-Json -Depth 6
        if ($issues.Count -gt 0) { exit 1 }
        exit 0
    }

    'launch' {
        Assert-InteractiveWindowsDesktop
        . $driverScript

        $resRoot = if ($ResourceDir) { (Resolve-Path -LiteralPath $ResourceDir).Path } else { (Resolve-Path -LiteralPath (Join-Path $repo 'work/resources')).Path }
        foreach ($dll in 'mpv-2.dll', 'onnxruntime.dll') {
            if (!(Test-Path -LiteralPath (Join-Path $resRoot "native/$dll") -PathType Leaf)) {
                throw "Missing $dll under $resRoot\native. Run pwsh -File native/windows/native-prepare.ps1 -WithDevModel."
            }
        }
        $builtExe = Join-Path $repo 'work/target/debug/surtitle.exe'
        if (!(Test-Path -LiteralPath $builtExe -PathType Leaf)) {
            throw "Missing $builtExe. Build first with: cargo build --locked -p surtitle --features e2e-test"
        }
        $ffmpeg = Resolve-FfmpegPath
        if (!$ffmpeg) { throw 'Missing ffmpeg.exe with sibling ffprobe.exe. Set SURTITLE_TEST_FFMPEG or add it to PATH.' }

        $id = if ($RunId) { $RunId } else { [Guid]::NewGuid().ToString('N').Substring(0, 12) }
        if ($id.IndexOfAny([IO.Path]::GetInvalidFileNameChars()) -ge 0 -or $id -match '[. ]\z') {
            throw 'RunId must be a single directory name such as study-01.'
        }
        $runDir = Join-Path $repo "work/verify/$id"
        $profileDir = Join-Path $runDir 'profile'
        $localAppData = Join-Path $runDir 'local-app-data'
        $evidenceDir = Join-Path $repo "work/test-results/verify/$id"
        if (Test-Path -LiteralPath $runDir) { throw "Scratch directory already exists: $runDir. Choose another -RunId." }
        $null = New-Item -ItemType Directory -Path $runDir
        $script:UiApp = $null
        try {
            $null = New-Item -ItemType Directory -Path $profileDir, $localAppData, $evidenceDir
            $fixtureVideo = $null
            if ($GenerateVideo -or $SeedFixture) {
                $fixtureVideo = New-FixtureVideo $ffmpeg $runDir '日本語 & verify lesson'
            }
            if ($SeedFixture) {
                Push-Location $repo
                try {
                    & cargo run --locked -p surtitle-core --example seed_fixture -- $profileDir $fixtureVideo | Out-Null
                } finally {
                    Pop-Location
                }
            }

            $isolatedExe = Join-Path $runDir 'surtitle-verify.exe'
            Copy-Item -LiteralPath $builtExe -Destination $isolatedExe

            $info = [Diagnostics.ProcessStartInfo]::new($isolatedExe)
            $info.UseShellExecute = $false
            $info.CreateNoWindow = $true
            $info.WorkingDirectory = $repo
            $info.Environment['LOCALAPPDATA'] = $localAppData
            $info.Environment['SURTITLE_E2E_DATA_DIR'] = $profileDir
            $info.Environment['SURTITLE_E2E_RESOURCE_DIR'] = $resRoot
            $info.Environment['SURTITLE_E2E_AI_SCENARIO'] = $AiScenario
            $info.Environment['SURTITLE_TEST_FFMPEG'] = $ffmpeg
            foreach ($drop in 'SURTITLE_E2E_AI_RECOVERY', 'SURTITLE_E2E_TRANSCRIPT_REVIEW', 'SURTITLE_E2E_REAL_RENDERER', 'SURTITLE_E2E_CHILD_VIDEO', 'SURTITLE_E2E_CANDIDATE_TIMELINE') {
                $null = $info.Environment.Remove($drop)
            }

            $script:UiApp = [Diagnostics.Process]::Start($info)
            $window = Wait-UiState { Get-AppWindow } 'the native Surtitle window' 60
            $null = Wait-Ui -Id 'nav-library' -Enabled -Seconds 60
            $null = [SurtitleUiDesktop]::Activate([IntPtr]$window.Current.NativeWindowHandle)

            $sessionFile = Join-Path $runDir 'session.json'
            $sessionRecord = [ordered]@{
                runId = $id
                pid = $script:UiApp.Id
                exePath = $isolatedExe
                runDir = $runDir
                profileDir = $profileDir
                evidenceDir = $evidenceDir
                resourceDir = $resRoot
                aiScenario = $AiScenario
                ffmpegPath = $ffmpeg
                fixtureVideo = $fixtureVideo
                seeded = $SeedFixture.IsPresent
                startedUtc = [datetime]::UtcNow.ToString('o')
            }
            $sessionRecord | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $sessionFile -Encoding utf8
        } catch {
            # Until session.json is published, only the launcher can tear this run down.
            if ($script:UiApp -and !$script:UiApp.HasExited) {
                $script:UiApp.Kill($true)
                $null = $script:UiApp.WaitForExit(10000)
            }
            Remove-VerifyScratch $runDir
            throw
        }
        $sessionRecord['sessionFile'] = $sessionFile
        $sessionRecord | ConvertTo-Json -Depth 5
        if ($Hold) {
            [Console]::Out.Flush()
            $script:UiApp.WaitForExit()
        }
    }

    'click' {
        Assert-InteractiveWindowsDesktop
        . $driverScript
        $loaded = Read-SessionFile $Session
        Bind-SessionProcess $loaded.data
        $params = @{ Seconds = $Seconds }
        if ($Id) { $params['Id'] = $Id }
        if ($Name) { $params['Name'] = $Name }
        if ($Type) { $params['Type'] = $Type }
        if ($LikeName) { $params['LikeName'] = $true }
        if ($Physical) { $params['Physical'] = $true }
        if ($ViewportId) { $params['ViewportId'] = $ViewportId }
        Click-Ui @params
        [ordered]@{ action = 'click'; id = $Id; name = $Name; type = $Type; ok = $true } | ConvertTo-Json
    }

    'wait' {
        Assert-InteractiveWindowsDesktop
        . $driverScript
        $loaded = Read-SessionFile $Session
        Bind-SessionProcess $loaded.data
        $params = @{ Seconds = $Seconds }
        if ($Id) { $params['Id'] = $Id }
        if ($Name) { $params['Name'] = $Name }
        if ($Type) { $params['Type'] = $Type }
        if ($LikeName) { $params['LikeName'] = $true }
        if ($Enabled) { $params['Enabled'] = $true }
        $el = Wait-Ui @params
        $c = $el.Current
        [ordered]@{
            found = $true
            automationId = $c.AutomationId
            name = $c.Name
            controlType = $c.ControlType.ProgrammaticName
            enabled = $c.IsEnabled
            bounds = $c.BoundingRectangle.ToString([cultureinfo]::InvariantCulture)
        } | ConvertTo-Json
    }

    'wait-gone' {
        Assert-InteractiveWindowsDesktop
        . $driverScript
        $loaded = Read-SessionFile $Session
        Bind-SessionProcess $loaded.data
        $params = @{ Seconds = $Seconds }
        if ($Id) { $params['Id'] = $Id }
        if ($Name) { $params['Name'] = $Name }
        if ($Type) { $params['Type'] = $Type }
        if ($LikeName) { $params['LikeName'] = $true }
        Wait-UiGone @params
        [ordered]@{ gone = $true; id = $Id; name = $Name; type = $Type } | ConvertTo-Json
    }

    'set-text' {
        Assert-InteractiveWindowsDesktop
        . $driverScript
        if (!$Id) { throw 'Pass -Id <automation-id> for set-text.' }
        $loaded = Read-SessionFile $Session
        Bind-SessionProcess $loaded.data
        $window = Get-AppWindow
        Set-UiForeground $window
        $field = Wait-Ui -Id $Id -Type Edit -Enabled -Seconds $Seconds
        Click-Ui -Element $field
        $null = Wait-UiState {
            $focused = [Windows.Automation.AutomationElement]::FocusedElement
            [SurtitleUiDesktop]::ForegroundPid() -eq $script:UiApp.Id -and
                $focused -and $focused.Current.ProcessId -eq $script:UiApp.Id -and
                $focused.Current.AutomationId -eq $Id
        } "keyboard focus on $Id" $Seconds
        Send-UiKeys '^a'
        [SurtitleUiDesktop]::TypeUnicode($Text)
        $null = Wait-UiState {
            $current = Find-Ui -Id $Id -Type Edit
            $current -and $current.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq $Text
        } "entered text in $Id" $Seconds
        [ordered]@{ action = 'set-text'; id = $Id; length = $Text.Length; ok = $true } | ConvertTo-Json
    }

    'keys' {
        Assert-InteractiveWindowsDesktop
        . $driverScript
        if (!$Keys) { throw 'Pass -Keys <SendKeys-sequence>.' }
        $loaded = Read-SessionFile $Session
        Bind-SessionProcess $loaded.data
        Set-UiForeground (Get-AppWindow)
        Send-UiKeys $Keys
        [ordered]@{ action = 'keys'; keys = $Keys; ok = $true } | ConvertTo-Json
    }

    'file-dialog' {
        Assert-InteractiveWindowsDesktop
        . $driverScript
        $loaded = Read-SessionFile $Session
        Bind-SessionProcess $loaded.data
        $params = @{}
        if ($Cancel) { $params['Cancel'] = $true }
        if ($Save) { $params['Save'] = $true }
        if ($Paths) { $params['Paths'] = $Paths }
        Complete-FileDialog @params
        [ordered]@{ action = 'file-dialog'; cancel = $Cancel.IsPresent; save = $Save.IsPresent; ok = $true } | ConvertTo-Json
    }

    'snapshot' {
        Assert-InteractiveWindowsDesktop
        . $driverScript
        $loaded = Read-SessionFile $Session
        Bind-SessionProcess $loaded.data
        $stem = if ($Name) { $Name } else { 'snapshot-' + [datetime]::UtcNow.ToString('yyyyMMddTHHmmss') }
        (Save-UiSnapshot $stem) | ConvertTo-Json
    }

    'db' {
        $loaded = Read-SessionFile $Session
        $json = Read-StoreState $loaded.data.profileDir
        if ($Out) {
            $dest = Join-Path $loaded.data.evidenceDir "$Out.db.json"
            $json | Set-Content -LiteralPath $dest -Encoding utf8
        }
        Write-Output $json
    }

    'cleanup' {
        $loaded = Read-SessionFile $Session
        $s = $loaded.data
        $terminated = 'already-exited'
        $proc = Get-Process -Id ([int]$s.pid) -ErrorAction SilentlyContinue
        if ($proc -and !$proc.HasExited) {
            if ($proc.Path -cne $s.exePath) {
                throw "Refusing to stop PID $($s.pid): executable '$($proc.Path)' does not match '$($s.exePath)'."
            }
            $closedGracefully = $false
            if ($IsWindows -and [Environment]::UserInteractive -and [Threading.Thread]::CurrentThread.ApartmentState -eq 'STA') {
                . $driverScript
                $script:UiApp = $proc
                $root = Get-AppWindow
                if ($root) {
                    $handle = [IntPtr]$root.Current.NativeWindowHandle
                    if ([SurtitleUiDesktop]::IsWindowEnabled($handle) -and
                        [SurtitleUiDesktop]::PostMessage($handle, 0x0010, [UIntPtr]::Zero, [IntPtr]::Zero)) {
                        $closedGracefully = $proc.WaitForExit(25000)
                    }
                }
            }
            if ($closedGracefully) {
                $proc.Refresh()
                $terminated = if ($null -ne $proc.ExitCode) { "closed-gracefully (exit=$($proc.ExitCode))" } else { 'closed-gracefully' }
            } else {
                $proc.Kill($true)
                $null = $proc.WaitForExit(10000)
                $terminated = 'killed-owned-tree'
            }
        }
        $scratchRemoved = $false
        if (!$KeepScratch -and $s.runDir -and (Test-Path -LiteralPath $s.runDir)) {
            Remove-VerifyScratch $s.runDir
            $scratchRemoved = $true
        }
        [ordered]@{
            action = 'cleanup'
            runId = $s.runId
            pid = $s.pid
            processOutcome = $terminated
            scratchRemoved = $scratchRemoved
            evidenceDir = $s.evidenceDir
            evidencePreserved = (Test-Path -LiteralPath $s.evidenceDir -PathType Container)
        } | ConvertTo-Json
    }
}
