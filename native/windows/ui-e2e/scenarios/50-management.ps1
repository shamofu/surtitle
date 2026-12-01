# All destructive operations below target data created by this test run.
Click-Ui -Id nav-cards
Click-Ui -Id notebook-cards
$editCard = Wait-Ui -Id 'edit-card-*' -Enabled
$editCardId = $editCard.Current.AutomationId
Click-Ui -Element $editCard
if ($JapaneseIme) {
    Invoke-UiStory 'native-japanese-ime' {
        . (Join-Path $PSScriptRoot '../japanese-ime.ps1')
    }
}
Click-Ui -Id card-form-audio -Enabled
Click-Ui -Id suspend-card -Name 'Suspend review'
Click-Ui -Id suspend-card -Name 'Resume review'
$null = Wait-Ui -Id suspend-card -Name 'Suspend review'
Click-Ui -Id delete-card
$confirmation = Wait-UiState { Get-FileDialog } 'the Windows delete confirmation'
$null = Wait-Ui -Name 'Delete this phrase and its review history?' -Root $confirmation
# Standard Win32 IDNO/IDYES, independent of the OS display language.
Click-Ui -Id 7 -Type Button -Root $confirmation
$null = Wait-UiState { !(Get-FileDialog) } 'the cancelled confirmation to close'
$null = Wait-Ui -Id delete-card -Enabled
Click-Ui -Id delete-card
$confirmation = Wait-UiState { Get-FileDialog } 'the second delete confirmation'
$null = Wait-Ui -Name 'Delete this phrase and its review history?' -Root $confirmation
Click-Ui -Id 6 -Type Button -Root $confirmation
$null = Wait-UiState { !(Get-FileDialog) } 'the accepted confirmation to close'
Wait-UiGone -Id delete-card
$null = Wait-Ui -Id notebook-cards
Wait-UiGone -Id $editCardId

Click-Ui -Id nav-library
$item = Wait-Ui -Name $script:MainTitle -Type Button
$mediaId = $item.Current.AutomationId.Substring('study-'.Length)
Click-Ui -Id "manage-media-$mediaId"
Click-Ui -Id remove-media
Click-Ui -Id cancel-media-change -Enabled
Wait-UiGone -Id confirm-media-change
Click-Ui -Id remove-media -Enabled
Click-Ui -Id confirm-media-change -Enabled
$null = Wait-UiState {
    $remove = Find-Ui -Id remove-media
    $remove -and !$remove.Current.IsEnabled -and (Find-Ui -Id close-media -Enabled)
} 'the confirmed removal to finish'
Click-Ui -Id close-media -Enabled
Wait-UiGone -Id close-media
$null = Wait-Ui -Id library-add-media
Wait-UiGone -Id "study-$mediaId"
if (!(Test-Path -LiteralPath $script:FixtureVideo -PathType Leaf) -or
    !(Test-Path -LiteralPath (Join-Path $script:ProfileDir 'relinked lesson.mp4') -PathType Leaf)) {
    throw 'Removing the library item deleted the original video'
}
