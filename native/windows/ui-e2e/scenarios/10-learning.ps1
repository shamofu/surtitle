# Continue with the candidate captured in the transcription scenario.
Click-Ui -Id nav-cards
Click-Ui -Id notebook-candidates
Click-Ui -Id source-preview-audio -Enabled
Click-Ui -Id source-term -Enabled
Send-UiKeys '^a'
Send-UiKeys 'practice phrase'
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
Click-Ui -Id review-reveal -Enabled
Click-Ui -Id review-rate-good -Enabled
$null = Wait-Ui -Id review-return -Enabled
Click-Ui -Id review-undo -Enabled
Click-Ui -Id review-reveal -Enabled
Click-Ui -Id review-rate-good -Enabled
$return = Wait-Ui -Id review-return -Enabled
if ($return.Current.Name -ne "Return to $script:MainTitle") {
    throw "Review did not retain its source media: $($return.Current.Name)"
}
Click-Ui -Element $return
$null = Wait-Ui -Id player-viewport
