# The mock goes through the same approval ledger as Vertex AI. A local
# preview or a finished classification must never start another paid job.
function Read-ApprovedResult([string]$label, [string]$model = 'gemini-offline-fixture') {
    $null = Wait-Ui -Id ai-mock-notice -Name 'Test AI · no external sends'
    $null = Wait-Ui -Id ai-request-destination -Name "*$model*" -LikeName
    Click-Ui -Id approve-ai-quote -Name $label -Seconds 60
    Click-Ui -Id ai-stage-results -Seconds 90
}

Click-Ui -Id study-rail-tools
Click-Ui -Id ai-translate -Enabled
Read-ApprovedResult 'Translate (paid)'
$null = Wait-Ui -Id 'ai-translation-*-source' -Name 'Mock subtitle 1.'
$null = Wait-Ui -Id 'ai-translation-*-text' -Name '模擬訳：Mock subtitle 1.'

Click-Ui -Id study-rail-transcript
Click-Ui -Name 'Subtitle actions' -Type Button
Click-Ui -Name 'Study this scene' -Type MenuItem
Click-Ui -Id ai-explanation -Enabled
Read-ApprovedResult 'Generate notes (paid)'
$null = Wait-Ui -Id 'ai-suggestion-*-explanation' -Name 'Offline mock study tip.'
$null = Wait-Ui -Id 'ai-suggestion-*-translation' -Name '模擬訳：Mock subtitle 1.'
Assert-UiSendCount 3 3

# The full run has a saved card for the first scene. Use new material in
# both the standalone and full runs so the saved scene stays excluded.
Set-UiFixtureSubtitles 'We ran out of milk.'
Click-Ui -Id study-rail-suggestions
Click-Ui -Id ai-vocabulary -Enabled
Read-ApprovedResult 'Find scenes (paid)' 'gemini-decision-2'
Click-Ui -Id show-study-scenes -Enabled
Click-Ui -Id scene-play-0 -Enabled
Click-Ui -Name Select -Enabled
Click-Ui -Id study-selected-scenes -Enabled
$null = Wait-Ui -Id approve-ai-quote -Enabled
Assert-UiSendCount 4 4
Read-ApprovedResult 'Generate notes (paid)'
$null = Wait-Ui -Id 'ai-suggestion-*-meaning' -Name '模擬の語義'
$null = Wait-Ui -Id 'ai-suggestion-*-translation' -Name '模擬訳：We ran out of milk.'
Click-Ui -Name 'Save to candidates' -Type Button
$null = Wait-Ui -Name 'Saved to candidates' -Type Button
Assert-UiSendCount 5 5
