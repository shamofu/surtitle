# Run the recommendation and generation path without the transcription and
# translation jobs included in the larger 15-text-ai regression scenario.
[CmdletBinding()]
param([switch]$Compact)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../../..'))
$verify = Join-Path $PSScriptRoot 'surtitle-verify.ps1'
$runId = [guid]::NewGuid().ToString('N')
$runDir = Join-Path $repo "work/verify/$runId"
$session = Join-Path $runDir 'session.json'
$evidence = Join-Path $repo "work/test-results/verify/$runId"
$line = 'We ran out of milk.'
$meaning = '模擬の語義'
$translation = "模擬訳：$line"

function Save-SceneStep([string]$Step, [int]$Approved, [int]$Candidates) {
    $null = & $verify snapshot -Session $session -Name $Step
    $db = & $verify db -Session $session -Out $Step | ConvertFrom-Json
    [ordered]@{
        time = [datetime]::UtcNow.ToString('o')
        step = $Step
        approved = $db.aiJobsApproved
        dispatched = $db.aiAttemptsDispatched
        unknown = $db.aiAttemptsUnknown
        candidates = $db.candidateCount
    } | ConvertTo-Json -Compress | Add-Content -LiteralPath (Join-Path $evidence 'steps.jsonl')
    if (!$db.preferences.mockProfile -or !$db.learningDbExists -or !$db.aiUsageDbExists) {
        throw "$Step requires the isolated mock profile and both databases."
    }
    if ($db.aiJobsApproved -ne $Approved -or $db.aiAttemptsDispatched -ne $Approved -or
        $db.aiAttemptsUnknown -ne 0 -or $db.candidateCount -ne $Candidates) {
        throw "$Step expected $Approved approvals, $Approved sends, no unknown outcomes and $Candidates candidates. See $Step.db.json."
    }
}

function Confirm-MockRequest([string]$Label, [string]$Model) {
    $null = Wait-Ui -Id ai-mock-notice -Name 'Test AI · no external sends'
    $null = Wait-Ui -Id ai-request-destination -Name "* · $Model · *" -LikeName
    Click-Ui -Id approve-ai-quote -Name $Label -Seconds 60
    Click-Ui -Id ai-stage-results -Seconds 90
}

function Assert-PreviewControl([string]$Name) {
    # In a narrow window Scenes and Watch occupy the same pane.
    $watch = Find-Ui -Name Watch -Type Button
    if ($Compact -and !$watch) { throw 'Expected a separate Watch tab in the compact window.' }
    if ($watch) { Click-Ui -Element $watch }
    $null = Wait-Ui -Id play-toggle -Name $Name
    if ($watch) {
        $null = & $verify snapshot -Session $session -Name "watch-$Name"
        Click-Ui -Id study-rail-suggestions
        $null = Wait-Ui -Id scene-play-0 -Enabled
    }
}

function Show-CandidateSave {
    # UIA reports the full list even where the outer review pane clips it.
    # The bottom Close button belongs to the fixed footer, below the list.
    $window = Get-AppWindow
    $close = [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty, 'Close')
    $footer = $window.FindAll([Windows.Automation.TreeScope]::Descendants, $close) |
        ForEach-Object { $_.Current.BoundingRectangle } |
        Where-Object { !$_.IsEmpty } | Measure-Object -Property Top -Maximum
    if (!$footer.Count) { throw 'Cannot locate the review footer.' }
    $save = Wait-Ui -Name 'Save to candidates' -Type Button -Enabled
    if ($save.Current.BoundingRectangle.Bottom -le $footer.Maximum) { return }

    $anchor = (Wait-Ui -Id show-study-scenes).Current.BoundingRectangle
    $handle = [IntPtr]$window.Current.NativeWindowHandle
    if (![SurtitleUiDesktop]::PostMouseWheel($handle, $anchor.X + $anchor.Width / 2, $anchor.Y + $anchor.Height / 2, -480)) {
        throw 'Cannot scroll the review pane.'
    }
    $null = Wait-UiState {
        $button = Find-Ui -Name 'Save to candidates' -Type Button -Enabled
        $button -and $button.Current.BoundingRectangle.Bottom -le $footer.Maximum
    } 'Save to candidates above the footer' 5
}

function Read-SavedCandidate {
    $probe = @'
import json, pathlib, sqlite3, sys
path = pathlib.Path(sys.argv[1], "data-v1", "learning.sqlite")
with sqlite3.connect(path.as_uri() + "?mode=ro", uri=True) as db:
    row, = db.execute("SELECT data FROM editor_drafts WHERE kind='phrase' AND source_key LIKE 'capture:%'")
    fields = json.loads(row[0])["fields"]
    print(json.dumps({k: fields[k] for k in ("example", "meaning", "translation")}))
'@
    & python -c $probe $script:ProfileDir | ConvertFrom-Json
}

Push-Location $repo
try {
    & cargo build --locked -p surtitle --features e2e-test
    & python -c 'import sqlite3'
    $preflight = & $verify doctor | ConvertFrom-Json
    if (!$preflight.healthy) { throw ($preflight.issues -join ' ') }
    if (Get-Process -Name surtitle-ui-test,surtitle-verify -ErrorAction SilentlyContinue) {
        throw 'Another Surtitle UI test is running. Do not share the desktop.'
    }
    Write-Host "Scene evidence: $evidence"
    $run = & $verify launch -RunId $runId -AiScenario success -GenerateVideo | ConvertFrom-Json
    $doctor = & $verify doctor -Session $session | ConvertFrom-Json
    $doctor | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $evidence 'doctor.json')
    if (!$doctor.healthy -or !$doctor.session.navLibraryEnabled -or $doctor.session.aiScenario -ne 'success' -or
        $doctor.session.profileDir -cne (Join-Path $runDir 'profile')) {
        throw 'The isolated mock session is not ready. See doctor.json.'
    }

    . (Join-Path $repo 'native/windows/ui-e2e/driver.ps1')
    . (Join-Path $repo 'native/windows/ui-e2e/import-and-transcribe.ps1')
    $script:UiApp = Get-Process -Id $run.pid
    if ($script:UiApp.Path -cne $run.exePath) { throw 'The fixture process changed.' }
    $script:ProfileDir = $run.profileDir
    $script:FixtureVideo = $run.fixtureVideo
    $script:MainTitle = [IO.Path]::GetFileNameWithoutExtension($run.fixtureVideo)

    if ($Compact) { Set-CompactUiWindow (Get-AppWindow) }
    $null = Wait-Ui -Id library-empty-action -Enabled
    Save-SceneStep '00-empty' 0 0
    Register-UiFixtureMedia
    Set-UiFixtureSubtitles $line
    Save-SceneStep '01-import-subtitles' 0 0

    Click-Ui -Id study-rail-suggestions
    Click-Ui -Id ai-vocabulary
    $null = Wait-Ui -Id approve-ai-quote -Name 'Find scenes (paid)' -Enabled
    Save-SceneStep '02-review-recommendation' 0 0
    Confirm-MockRequest 'Find scenes (paid)' 'gemini-decision-2'
    Click-Ui -Id show-study-scenes
    $null = Wait-Ui -Id scene-play-0 -Enabled
    Assert-PreviewControl Play
    $null = Wait-Ui -Id study-selected-scenes -Name 'Study selected (0)'
    Save-SceneStep '03-recommend' 1 0

    Click-Ui -Id scene-play-0
    Assert-PreviewControl Pause
    Click-Ui -Name Select -Type CheckBox
    $null = Wait-Ui -Id study-selected-scenes -Name 'Study selected (1)' -Enabled
    Save-SceneStep '04-preview-select' 1 0
    Click-Ui -Id study-selected-scenes
    $null = Wait-Ui -Id approve-ai-quote -Name 'Generate notes (paid)' -Enabled
    Save-SceneStep '05-review-generation' 1 0
    Confirm-MockRequest 'Generate notes (paid)' 'gemini-offline-fixture'
    $null = Wait-Ui -Id 'ai-suggestion-*-example' -Name $line
    $null = Wait-Ui -Id 'ai-suggestion-*-meaning' -Name $meaning
    $null = Wait-Ui -Id 'ai-suggestion-*-translation' -Name $translation
    Save-SceneStep '06-generate' 2 0

    Show-CandidateSave
    Click-Ui -Name 'Save to candidates' -Type Button -ViewportId ai-review-candidates-scroll
    $null = Wait-Ui -Name 'Saved to candidates' -Type Button
    Save-SceneStep '07-save' 2 1
    $saved = Read-SavedCandidate
    $saved | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $evidence 'candidate.json')
    if ($saved.example -cne $line -or $saved.meaning -cne $meaning -or $saved.translation -cne $translation) {
        throw 'The saved candidate differs from the displayed scene. See candidate.json.'
    }
} catch {
    if (Test-Path -LiteralPath $evidence) {
        $_ | Out-String | Set-Content -LiteralPath (Join-Path $evidence 'failure.txt')
        if (Test-Path -LiteralPath $session) {
            try { $null = & $verify snapshot -Session $session -Name failure } catch { Write-Warning "$_" }
            try { $null = & $verify db -Session $session -Out failure } catch { Write-Warning "$_" }
        }
    }
    throw
} finally {
    Pop-Location
    if (Test-Path -LiteralPath $session) {
        & $verify cleanup -Session $session | Set-Content -LiteralPath (Join-Path $evidence 'cleanup.json')
    }
    if (Test-Path -LiteralPath $runDir) { throw "Fixture still present: $runDir" }
}

$steps = Get-Content -LiteralPath (Join-Path $evidence 'steps.jsonl') | ConvertFrom-Json
if ($steps.Count -ne 8) { throw 'The scene evidence is incomplete.' }
foreach ($step in $steps) {
    foreach ($suffix in '.png', '.uia.txt', '.db.json') {
        $file = Get-Item -LiteralPath (Join-Path $evidence ($step.step + $suffix))
        if (!$file.Length) { throw "Empty evidence file: $file" }
    }
}
$steps | Format-Table -AutoSize
Write-Host "Verified scene study: $evidence"
