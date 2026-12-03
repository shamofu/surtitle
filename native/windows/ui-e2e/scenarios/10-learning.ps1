function Set-CandidateField([string]$Id, [string]$Text) {
    Set-UiForeground (Get-AppWindow)
    $field = Wait-Ui -Id $Id -Type Edit -Enabled
    Click-Ui -Element $field
    $null = Wait-UiState {
        $focused = [Windows.Automation.AutomationElement]::FocusedElement
        [SurtitleUiDesktop]::ForegroundPid() -eq $script:UiApp.Id -and
            $focused -and $focused.Current.ProcessId -eq $script:UiApp.Id -and
            $focused.Current.AutomationId -eq $Id
    } "keyboard focus on $Id"
    Send-UiKeys '^a'
    Send-UiKeys $Text
    $null = Wait-UiState {
        $current = Find-Ui -Id $Id -Type Edit
        $current -and $current.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq $Text
    } "the entered text in $Id"
}

function Write-CandidateEvidence($State) {
    $State | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $script:EvidenceDir 'candidate-before-save.json')
}

function Save-UiLivenessCheckpoint([IntPtr]$Handle, $State, $Watch, [string]$Stage) {
    $Watch.stage = $State.stage = $Stage
    $ownerId = 0
    $threadId = [SurtitleUiDesktop]::GetWindowThreadProcessId($Handle, [ref]$ownerId)
    $responsive = if ($threadId -and !$script:UiApp.HasExited -and
        $ownerId -eq $script:UiApp.Id -and $script:UiApp.Path -eq $script:UiExe) {
        [SurtitleUiDesktop]::RespondsToMessages($Handle)
    }
    if ($responsive -eq $false) { $Watch.probeOnExit = $true }
    $State.checkpoints.Add([ordered]@{
        stage = $Stage; utc = [datetime]::UtcNow.ToString('o'); responsive = $responsive
    })
    Write-CandidateEvidence $State
}

function Save-CandidateView([IntPtr]$Handle, $Geometry, [string]$Stem) {
    $origin = [SurtitleUiDesktop+Point]::new()
    if (![SurtitleUiDesktop]::ClientToScreen($Handle, [ref]$origin)) { throw 'Cannot locate the fixture client area.' }
    $client = [SurtitleUiDesktop+Rect]::new()
    if (![SurtitleUiDesktop]::GetClientRect($Handle, [ref]$client)) { throw 'Cannot measure the fixture client area.' }
    $Geometry.clientOrigin = @($origin.X, $origin.Y)
    $Geometry.clientSize = @($client.Right, $client.Bottom)
    $Geometry.workArea = [Windows.Forms.Screen]::FromHandle($Handle).WorkingArea.ToString()
    $Geometry.dpi = [SurtitleUiDesktop]::GetDpiForWindow($Handle)
    Save-UiCandidateImage $Handle $client.Right $client.Bottom $Stem
}

function Invoke-CandidateSave($Main, [IntPtr]$Handle, $State, $Watch) {
    Save-UiLivenessCheckpoint $Handle $State $Watch 'locating-button'
    # The save button is pinned outside the form's scroll area. UIA Invoke
    # clicks its center in GPUI. Record that point immediately before dispatch.
    $save = Wait-UiState {
        $element = Find-Ui -Root $Main -Id save-source
        $State.buttonFound = $null -ne $element
        $State.buttonType = $null
        $State.enabled = $null
        $State.button = $null
        if ($element) {
            $State.buttonType = $element.Current.ControlType.ProgrammaticName
            $State.enabled = $element.Current.IsEnabled
            $State.button = $element.Current.BoundingRectangle.ToString([cultureinfo]::InvariantCulture)
            if ($State.buttonType -eq 'ControlType.Button' -and $State.enabled) { return $element }
        }
    } 'an enabled save-source button'
    Save-UiLivenessCheckpoint $Handle $State $Watch 'hit-test'
    Set-UiForeground $Main
    $bounds = $save.Current.BoundingRectangle
    $center = $null
    $hit = $null
    if (!$bounds.IsEmpty -and $bounds.Width -gt 0 -and $bounds.Height -gt 0) {
        $center = [Windows.Point]::new($bounds.Left + $bounds.Width / 2, $bounds.Top + $bounds.Height / 2)
        $hit = [Windows.Automation.AutomationElement]::FromPoint($center)
    }
    $ownedHit = $hit -and $hit.Current.ProcessId -eq $script:UiApp.Id
    $State.window = $Main.Current.BoundingRectangle.ToString([cultureinfo]::InvariantCulture)
    $State.center = if ($null -ne $center) { $center.ToString([cultureinfo]::InvariantCulture) }
    $State.hitInFixture = $ownedHit
    $State.hitId = if ($ownedHit) { $hit.Current.AutomationId }
    Write-CandidateEvidence $State
    while ($hit -and $hit.Current.ProcessId -eq $script:UiApp.Id) {
        if ([Windows.Automation.Automation]::Compare($hit, $save)) {
            Save-UiLivenessCheckpoint $Handle $State $Watch 'invoking'
            $save.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
            Save-UiLivenessCheckpoint $Handle $State $Watch 'invoked'
            return $save
        }
        $hit = [Windows.Automation.TreeWalker]::RawViewWalker.GetParent($hit)
    }
    throw 'The center of the candidate save button does not hit the button. See candidate-before-save.json.'
}

# Continue with the candidate captured in the transcription scenario.
Click-Ui -Id nav-cards
Click-Ui -Id notebook-candidates
$main = Get-AppWindow
$candidateHandle = [IntPtr]$main.Current.NativeWindowHandle
$observation = [ordered]@{
    stage = 'opening-candidate'; buttonFound = $null; saveDisabledAfterInvoke = $null
    previewWindow = [ordered]@{}; checkpoints = [Collections.Generic.List[object]]::new()
}
$watch = [hashtable]::Synchronized(@{ stage = $observation.stage; stop = $false; probeOnExit = $false })
$job = Start-ThreadJob -FilePath (Join-Path $PSScriptRoot '../candidate-watchdog.ps1') -ArgumentList @(
    $script:UiApp, $script:UiExe, $candidateHandle, $watch, $script:EvidenceDir, (Join-Path $repo 'work/target/debug'))
try {
    $preview = Wait-Ui -Id source-preview-audio -Enabled
    Save-UiLivenessCheckpoint $candidateHandle $observation $watch 'capturing-before-preview'
    try {
        $observation.previewCaptureMethod = Save-CandidateView $candidateHandle $observation.previewWindow 'candidate-before-preview'
    } catch {
        $observation.previewCaptureError = $_.Exception.Message
        Write-Warning "Before-preview capture failed: $($observation.previewCaptureError)"
    }
    Save-UiLivenessCheckpoint $candidateHandle $observation $watch 'invoking-preview'
    Click-Ui -Element $preview
    Save-UiLivenessCheckpoint $candidateHandle $observation $watch 'entering-term'
    Set-CandidateField source-term 'practice phrase'
    Save-UiLivenessCheckpoint $candidateHandle $observation $watch 'entering-meaning'
    $answer = 'meaning visible only after reveal'
    Set-CandidateField source-meaning $answer
    Save-UiLivenessCheckpoint $candidateHandle $observation $watch 'waiting-for-preview'
    $null = Wait-Ui -Id source-preview-audio -Enabled -Seconds 90
    if ($previewError = Find-Ui -Id source-error) {
        throw "Candidate audio preview failed: $($previewError.Current.Name)"
    }
    Save-UiLivenessCheckpoint $candidateHandle $observation $watch 'capturing-before-save'
    try {
        $observation.captureMethod = Save-CandidateView $candidateHandle $observation 'candidate-before-save'
    } catch {
        $observation.captureError = $_.Exception.Message
        Write-Warning "Before-save capture failed: $($observation.captureError)"
    }
    $save = Invoke-CandidateSave $main $candidateHandle $observation $watch
    $review = Wait-UiState {
        if ($saveError = Find-Ui -Id source-error) {
            throw "Candidate save failed: $($saveError.Current.Name)"
        }
        $button = Find-Ui -Id notebook-review -Enabled
        if (!$button -and !$observation.saveDisabledAfterInvoke) {
            $observation.saveDisabledAfterInvoke = !$save.Current.IsEnabled
        }
        $button
    } 'the saved candidate to be available for review' 150
    Save-UiLivenessCheckpoint $candidateHandle $observation $watch 'review-available'
} catch {
    try { Save-UiLivenessCheckpoint $candidateHandle $observation $watch $observation.stage } catch { Write-Warning "Could not write save-button state: $_" }
    Write-Warning "Candidate save stopped at '$($observation.stage)'. See candidate-before-save.json."
    try { Save-CandidateStoreEvidence } catch {
        Write-Warning "Could not read candidate save state: $_"
    }
    throw
} finally {
    $watch.stop = $true
    try {
        if (!(Wait-Job $job -Timeout 20)) { Write-Warning 'Candidate watchdog exceeded its cleanup deadline.' }
        else { Receive-Job $job -ErrorAction Stop }
    } catch { Write-Warning "Candidate watchdog failed: $_" }
    try { Remove-Job $job -Force } catch { Write-Warning "Could not remove the candidate watchdog: $_" }
}
Click-Ui -Element $review

# An answer must be revealed before it can be rated. Undoing the rating must
# restore the same card, and the second rating must advance to completion.
foreach ($attempt in 1, 2) {
    $null = Wait-Ui -Id review-reveal -Enabled
    $null = Wait-Ui -Id review-audio -Enabled
    if ((Find-Ui -Name 'practice phrase') -or (Find-Ui -Name $answer) -or (Find-Ui -Id review-rate-good)) {
        throw 'A concealed answer or its rating controls were exposed to UI Automation.'
    }
    Click-Ui -Id review-reveal -Enabled
    $null = Wait-Ui -Name 'practice phrase'
    $null = Wait-Ui -Name $answer
    $null = Wait-Ui -Id review-rate-again -Name '1 Again (*' -LikeName
    $null = Wait-Ui -Id review-rate-good -Name '3 Good (*' -LikeName
    Click-Ui -Id review-rate-good -Enabled
    $return = Wait-Ui -Id review-return -Enabled
    if ((Find-Ui -Name $answer) -or (Find-Ui -Id review-rate-good)) {
        throw 'The completed review still exposes the previous answer or rating controls.'
    }
    if ($attempt -eq 1) { Click-Ui -Id review-undo -Enabled }
}
if ($return.Current.Name -ne "Return to $script:MainTitle") {
    throw "Review did not retain its source media: $($return.Current.Name)"
}
Click-Ui -Element $return
$null = Wait-Ui -Id player-viewport
Click-Ui -Id study-rail-tools
$null = Wait-Ui -Id study-export -Enabled
if (Find-Ui -Id 'cue-play-*') { throw 'The inactive transcript still exposes cue actions.' }
Click-Ui -Id study-rail-transcript
$null = Wait-Ui -Id 'cue-play-*'
if (Find-Ui -Id study-export) { throw 'The inactive tools tab still exposes its export action.' }

$viewport = Wait-Ui -Id player-viewport
if ((Wait-Ui -Id play-toggle).Current.Name -eq 'Pause') { Click-Ui -Id play-toggle }
$null = Wait-Ui -Id play-toggle -Name 'Play'
Click-Ui -Element $viewport -Physical
$null = Wait-Ui -Id play-toggle -Name 'Pause'
Click-Ui -Element $viewport -Physical
$null = Wait-Ui -Id play-toggle -Name 'Play'
$slider = Wait-Ui -Name 'Playback position' -Type Slider
$range = $slider.GetCurrentPattern([Windows.Automation.RangeValuePattern]::Pattern)
$before = $range.Current.Value
$forward = $before -le ($range.Current.Minimum + $range.Current.Maximum) / 2
Move-UiPointer $viewport
$wheel = if ($forward) { -120 } else { 120 }
[SurtitleUiDesktop]::mouse_event(0x0800, 0, 0, $wheel, [UIntPtr]::Zero)
$null = Wait-UiState {
    $value = $range.Current.Value
    if ($forward) { $value -gt $before } else { $value -lt $before }
} 'a wheel step over the video to seek the paused Player'
$main = Get-AppWindow
$windowed = $main.Current.BoundingRectangle
Click-Ui -Id player-fullscreen
$null = Wait-UiState {
    $bounds = $main.Current.BoundingRectangle
    $bounds.Width -gt $windowed.Width -or $bounds.Height -gt $windowed.Height
} 'fullscreen playback to enlarge the native window'
Send-UiKeys '{ESC}'
$null = Wait-UiState {
    $bounds = $main.Current.BoundingRectangle
    $bounds.Width -eq $windowed.Width -and $bounds.Height -eq $windowed.Height
} 'Escape to restore the windowed player'

# Both images are required. Complete the study and review assertions first so
# a capture error cannot replace the scenario's original failure.
$imageErrors = @(
    if ($observation.previewCaptureError) { "before preview: $($observation.previewCaptureError)" }
    if ($observation.captureError) { "before save: $($observation.captureError)" }
)
if ($imageErrors.Count) { throw "Candidate window capture failed ($($imageErrors -join ', '))." }
