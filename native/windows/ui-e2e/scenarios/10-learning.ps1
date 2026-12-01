# Continue with the candidate captured in the transcription scenario.
Click-Ui -Id nav-cards
Click-Ui -Id notebook-candidates
Click-Ui -Id source-preview-audio -Enabled
Click-Ui -Id source-term -Enabled
Send-UiKeys '^a'
Send-UiKeys 'practice phrase'
$answer = 'meaning visible only after reveal'
Click-Ui -Id source-meaning -Enabled
Send-UiKeys '^a'
Send-UiKeys $answer
$null = Wait-Ui -Id source-preview-audio -Enabled -Seconds 90
if ($previewError = Find-Ui -Id source-error) {
    throw "Candidate audio preview failed: $($previewError.Current.Name)"
}
Click-Ui -Id save-source -Enabled
$review = Wait-UiState {
    if ($saveError = Find-Ui -Id source-error) {
        throw "Candidate save failed: $($saveError.Current.Name)"
    }
    Find-Ui -Id notebook-review -Enabled
} 'the saved candidate to be available for review' 150
Click-Ui -Element $review

# An answer must be revealed before it can be rated. Undoing the rating must
# restore the same card, and the second rating must advance to completion.
foreach ($attempt in 1, 2) {
    $null = Wait-Ui -Id review-reveal -Enabled
    $null = Wait-Ui -Name 'practice phrase'
    if ((Find-Ui -Name $answer) -or (Find-Ui -Id review-rate-good)) {
        throw 'A concealed answer or its rating controls were exposed to UI Automation.'
    }
    Click-Ui -Id review-reveal -Enabled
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
