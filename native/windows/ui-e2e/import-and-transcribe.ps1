function Assert-UiAtStart {
    $null = Wait-Ui -Id 'play-toggle' -Name 'Play'
    $slider = Wait-Ui -Name 'Playback position' -Type Slider
    $range = $slider.GetCurrentPattern([Windows.Automation.RangeValuePattern]::Pattern).Current
    if ($range.Minimum -ne 0 -or $range.Maximum -le $range.Minimum -or $range.Value -ne $range.Minimum) {
        throw "First registration moved the paused playhead to $($range.Value) (range $($range.Minimum)..$($range.Maximum))."
    }
}

function Register-UiFixtureMedia {
    Click-Ui -Id 'library-empty-action'
    Complete-FileDialog -Paths @($script:FixtureVideo)
    # Exercise the reported first-open race: never play or reopen the imported
    # movie in order to make its duration available to local audio preparation.
    Assert-UiAtStart
}

function Open-UiTranscriptionReview {
    Register-UiFixtureMedia
    if (!(Find-Ui -Id 'empty-ai-transcription')) {
        Click-Ui -Id 'study-rail-transcript'
    }
    Click-Ui -Id 'empty-ai-transcription'
    $null = Wait-Ui -Id 'ai-request-heading'
    $null = Wait-Ui -Id 'ai-mock-notice'
    $null = Wait-UiState {
        if (Find-Ui -Name 'Refresh request' -Type Button) { throw 'Local audio preparation failed; the request offers a retry.' }
        Find-Ui -Id 'ai-request-material' -Name '*00:00:12*' -LikeName
    } 'the full 12-second audio range after local preparation' 180
    $null = Wait-Ui -Id 'ai-request-media' -Name $script:MainTitle
    $null = Wait-Ui -Id 'ai-request-destination' -Name '*gemini-offline-fixture*' -LikeName
    $null = Wait-Ui -Id 'ai-request-limit' -Name '*3*' -LikeName
    $watchTab = Find-Ui -Name 'Watch' -Type Button
    if ($watchTab) { Click-Ui -Element $watchTab }
    Assert-UiAtStart
    if ($watchTab) {
        Click-Ui -Id 'study-rail-transcription'
        $null = Wait-Ui -Id 'ai-request-media' -Name $script:MainTitle
    }
    Assert-UiSendCount 0 0
}

function Apply-UiFixtureTranscription {
    Open-UiTranscriptionReview
    Click-Ui -Id 'approve-ai-quote'

    $null = Wait-Ui -Id 'ai-stage-results' -Enabled -Seconds 90
    Click-Ui -Id 'ai-stage-results'
    $null = Wait-Ui -Id 'ai-transcript-*-text' -Name 'Mock subtitle 1.'
    $null = Wait-Ui -Id 'adopt-transcript-review' -Name 'Applied to subtitles'
    Assert-UiSendCount 1 1
    Click-Ui -Id 'study-rail-transcript'
    $null = Wait-Ui -Id 'cue-play-*' -Enabled
}

function Test-UiTranscription {
    # Start with zero media. Cancelling the OS chooser must not add a library row.
    Click-Ui -Id 'library-empty-action' -Physical
    Complete-FileDialog -Cancel
    Click-Ui -Id 'import-close'
    Wait-UiGone -Id 'import-close'
    $null = Wait-Ui -Id 'library-empty-action' -Enabled
    if (Find-Ui -Id 'study-*' -Type Button) { throw 'Cancelling the chooser registered a movie.' }

    Apply-UiFixtureTranscription
    Click-Ui -Id 'cue-play-*'
    # A narrow window shows either the transcript or the player. Use its
    # visible Watch tab to read the actual synchronized caption.
    $watchTab = Find-Ui -Name 'Watch' -Type Button
    if ($watchTab) { Click-Ui -Element $watchTab }
    $caption = Wait-Ui -Id 'caption-accessible-text' -Name 'Mock subtitle 1.'
    $bounds = $caption.Current.BoundingRectangle
    Click-Ui -Id save-phrase -Name 'Save as candidate' -Type Button
    $saved = Wait-Ui -Id save-phrase -Name Saved -Type Button -Enabled
    $caption = Wait-Ui -Id 'caption-accessible-text' -Name 'Mock subtitle 1.'
    if (!$bounds.Equals($caption.Current.BoundingRectangle)) {
        throw 'Saving a candidate moved the subtitle.'
    }
    Click-Ui -Element $saved
    $null = Wait-Ui -Name 'Open notebook (B)' -Type Button -Enabled
    $null = Wait-Ui -Name Undo -Type Button -Enabled
    Send-UiKeys '{ESC}'
    Wait-UiGone -Name 'Open notebook (B)' -Type Button
}

function Open-UiFixtureManagement {
    Click-Ui -Id nav-library
    $item = Wait-Ui -Id 'study-*' -Name $script:MainTitle -Type Button -Enabled
    $mediaId = $item.Current.AutomationId.Substring('study-'.Length)
    Click-Ui -Id "manage-media-$mediaId"
}

function Set-UiFixtureSubtitles([string]$Line) {
    $subtitle = Join-Path $script:ProfileDir 'prepared subtitles.srt'
    [IO.File]::WriteAllText($subtitle, "1`r`n00:00:00,000 --> 00:00:02,000`r`n$Line`r`n")
    Open-UiFixtureManagement
    Click-Ui -Id media-subtitles -Enabled
    Click-Ui -Id confirm-media-change -Enabled
    Complete-FileDialog -Paths @($subtitle)
    Click-Ui -Id close-media -Enabled
    Wait-UiGone -Id close-media
    Click-Ui -Id 'study-*' -Name $script:MainTitle -Type Button
    $transcript = Wait-Ui -Id 'study-rail-transcript' -Enabled
    $toggle = $null
    if ((Find-Ui -Name 'Watch' -Type Button) -or
        ($transcript.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$toggle) -and
            $toggle.Current.ToggleState -eq [Windows.Automation.ToggleState]::Off)) {
        Click-Ui -Element $transcript
    }
    Click-Ui -Id 'cue-play-*' -Enabled
    $watchTab = Find-Ui -Name 'Watch' -Type Button
    if ($watchTab) { Click-Ui -Element $watchTab }
    $null = Wait-Ui -Id caption-accessible-text -Name $Line
}

function Set-UiRelinkedFixture {
    $relinked = Join-Path $script:ProfileDir 'relinked lesson.mp4'
    Copy-Item -LiteralPath $script:FixtureVideo -Destination $relinked
    Open-UiFixtureManagement
    Click-Ui -Id media-relink -Enabled
    Complete-FileDialog -Paths @($relinked)
    Click-Ui -Id close-media -Enabled
    Wait-UiGone -Id close-media
}

function Test-UiMultiImport {
    Click-Ui -Id 'library-add-media'
    Click-Ui -Id 'import-review-files'
    Complete-FileDialog -Paths @($script:FixtureVideo, $script:FixtureSecond)
    Click-Ui -Id 'import-submit'
    # Each successfully registered row gains its own Open control. Wait for
    # both confirmations inside the active window before dismissing it.
    $null = Wait-UiState {
        $ids = foreach ($window in Get-AppWindows) {
            $buttons = [Windows.Automation.PropertyCondition]::new(
                [Windows.Automation.AutomationElement]::ControlTypeProperty, [Windows.Automation.ControlType]::Button)
            $window.FindAll([Windows.Automation.TreeScope]::Descendants, $buttons) |
                ForEach-Object { $_.Current.AutomationId } | Where-Object { $_ -like 'import-open-*' }
        }
        @($ids | Sort-Object -Unique).Count -eq 2
    } 'two registered files in the import dialog'
    $secondTitle = [IO.Path]::GetFileNameWithoutExtension($script:FixtureSecond)
    Click-Ui -Id 'import-close'
    Wait-UiGone -Id 'import-close'
    Restart-UiApp
    $null = Wait-Ui -Id 'study-*' -Name $script:MainTitle -Type Button
    $null = Wait-Ui -Id 'study-*' -Name $secondTitle -Type Button
    Assert-UiSendCount 0 0
}
