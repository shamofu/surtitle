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
$null = Wait-Ui -Id media-success -Name 'Subtitle version changed'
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
# The result and Close share the compact footer without covering one another.
$result = (Wait-Ui -Id media-success).Current.BoundingRectangle
$close = Wait-Ui -Id close-media -Enabled
if ($result.IsEmpty -or $result.Right -gt $close.Current.BoundingRectangle.Left) {
    throw 'The subtitle result must fit to the left of Close.'
}
Click-Ui -Element $close -Physical
Wait-UiGone -Id close-media
Assert-UiCaptionDrag $mediaWindow 'back-to-study'
Assert-UiCaptionDrag $mediaWindow 'notifications'
if ((Find-Ui -Id player-viewport) -or (Find-Ui -Id notification-history)) {
    throw 'Dragging the caption opened Study or notification history.'
}
Click-Ui -Id notifications -Physical
$history = Wait-Ui -Id notification-history
$null = Wait-Ui -Root $history -Name '*Subtitle version changed*' -LikeName
$null = Wait-Ui -Root $history -Name '*Subtitles imported*' -LikeName
Send-UiKeys '{ESC}'
Wait-UiGone -Id notification-history
$mediaWindow.GetCurrentPattern([Windows.Automation.TransformPattern]::Pattern).Resize($previousBounds.Width, $previousBounds.Height)
$null = Wait-UiState {
    $current = $mediaWindow.Current.BoundingRectangle
    [Math]::Abs($current.Width - $previousBounds.Width) -le 2 -and
        [Math]::Abs($current.Height - $previousBounds.Height) -le 2
} 'the original window size after closing media management'
Click-Ui -Name $script:MainTitle -Type Button
$null = Wait-Ui -Id player-viewport
if (!(Find-Ui -Id 'cue-play-*')) { Click-Ui -Id study-rail-transcript }
Click-Ui -Id 'cue-play-*' -Enabled
$watchTab = Find-Ui -Name 'Watch' -Type Button
if ($watchTab) { Click-Ui -Element $watchTab }
$null = Wait-Ui -Id caption-accessible-text -Name $testLine
