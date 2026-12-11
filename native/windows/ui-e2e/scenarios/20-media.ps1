# Use the registered work's management dialog, including the OS subtitle picker.
Click-Ui -Id nav-library
$libraryItem = Wait-Ui -Name $script:MainTitle -Type Button
$mediaId = $libraryItem.Current.AutomationId.Substring('study-'.Length)
Click-Ui -Id "manage-media-$mediaId"
Click-Ui -Id media-relink
Complete-FileDialog -Cancel
Click-Ui -Id media-relink -Enabled
$relinked = Join-Path $script:ProfileDir 'relinked lesson.mp4'
Copy-Item -LiteralPath $script:FixtureVideo -Destination $relinked
Complete-FileDialog -Paths @($relinked)

Click-Ui -Id media-streams -Enabled
Click-Ui -Id use-track-2 -Name 'Use audio' -Enabled -Seconds 120
$null = Wait-Ui -Id active-audio-track-2 -Name Active -Seconds 120
Click-Ui -Id use-track-3 -Name 'Extract subtitles' -Enabled -Seconds 120
Click-Ui -Id confirm-media-change -Enabled
$null = Wait-Ui -Id restore-subtitles-0 -Enabled -Seconds 120
Click-Ui -Id media-subtitles -Enabled
Click-Ui -Id confirm-media-change -Enabled
Complete-FileDialog -Cancel
$srtFile = Join-Path $script:ProfileDir '字幕 & practice.srt'
$testLine = 'Window test: the first sentence.'
[IO.File]::WriteAllText($srtFile, "1`r`n00:00:00,000 --> 00:00:02,000`r`n$testLine`r`n")
Click-Ui -Id media-subtitles -Enabled
Click-Ui -Id confirm-media-change -Enabled
Complete-FileDialog -Paths @($srtFile)
$null = Wait-Ui -Id restore-subtitles-1 -Enabled
$vttFile = Join-Path $script:ProfileDir 'another edition.vtt'
[IO.File]::WriteAllText($vttFile, "WEBVTT`n`n00:00:00.000 --> 00:00:02.000`nAlternate edition.`n")
Click-Ui -Id media-subtitles -Enabled
Click-Ui -Id confirm-media-change -Enabled
Complete-FileDialog -Paths @($vttFile)
$null = Wait-Ui -Id restore-subtitles-2 -Enabled
# Switching back to the previous SRT edition must restore its actual cue.
Click-Ui -Id restore-subtitles-0 -Enabled
Click-Ui -Id confirm-media-change -Enabled
$null = Wait-Ui -Id restore-subtitles-3 -Enabled
Wait-UiGone -Id confirm-media-change
# With four subtitle editions in a compact window, Remove is below the fixed footer.
$mediaWindow = Get-AppWindow
$previousBounds = $mediaWindow.Current.BoundingRectangle
Set-CompactUiWindow $mediaWindow
Show-UiTarget (Wait-Ui -Id media-relink)
$null = Wait-UiState {
    $viewport = (Find-Ui -Id media-scroll).Current.BoundingRectangle
    $remove = (Find-Ui -Id remove-media).Current.BoundingRectangle
    $viewport -and !$viewport.IsEmpty -and $remove -and !$remove.IsEmpty -and
        $remove.Top + $remove.Height / 2 -gt $viewport.Bottom
} 'the remove button below the visible media controls'
Click-Ui -Id remove-media -Enabled
Click-Ui -Id cancel-media-change
Wait-UiGone -Id confirm-media-change
$mediaWindow.GetCurrentPattern([Windows.Automation.TransformPattern]::Pattern).Resize($previousBounds.Width, $previousBounds.Height)
Click-Ui -Id close-media -Enabled
Wait-UiGone -Id close-media
Click-Ui -Name $script:MainTitle -Type Button
$null = Wait-Ui -Id player-viewport
if (!(Find-Ui -Id 'cue-play-*')) { Click-Ui -Id study-rail-transcript }
Click-Ui -Id 'cue-play-*' -Enabled
$watchTab = Find-Ui -Name 'Watch' -Type Button
if ($watchTab) { Click-Ui -Element $watchTab }
$null = Wait-Ui -Id caption-accessible-text -Name $testLine
