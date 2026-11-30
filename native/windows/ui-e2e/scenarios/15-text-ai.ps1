# Begin and approve each request from the work itself. Wait for actual saved
# response content, which also checks that the mock used this subtitle's ID.
function Open-CueMeaning {
    $null = Wait-Ui -Id study-rail-transcript
    if (Find-Ui -Name 'Explain this phrase' -Type Button -Enabled) { return }
    # A review can return between two captions. Choose the returned row itself
    # so the requested source does not depend on the player's current clock.
    if (!(Find-Ui -Name 'Subtitle actions' -Type Button) -and
        !(Find-Ui -Name 'Add or switch subtitles' -Type Button)) {
        Click-Ui -Id study-rail-transcript
    }
    Click-Ui -Name 'Subtitle actions' -Type Button
    Click-Ui -Name 'Meaning and phrases'
    $null = Wait-Ui -Name 'Explain this phrase' -Type Button -Enabled
}
function Read-ApprovedResult([string]$label) {
    $null = Wait-Ui -Id ai-mock-notice -Name 'Test AI · no external sends'
    $null = Wait-Ui -Id ai-request-destination -Name '*gemini-offline-fixture*' -LikeName
    Click-Ui -Id approve-ai-quote -Name $label -Seconds 60
    Click-Ui -Id ai-stage-results -Seconds 90
}

Open-CueMeaning
Click-Ui -Name Translate -Type Button
Read-ApprovedResult 'Translate (paid)'
$null = Wait-Ui -Id 'ai-translation-*-source' -Name 'Mock subtitle 1.'
$null = Wait-Ui -Id 'ai-translation-*-text' -Name '模擬訳：Mock subtitle 1.'
Open-CueMeaning
Click-Ui -Name 'Explain this phrase' -Type Button
Read-ApprovedResult 'Explain phrase (paid)'
$null = Wait-Ui -Id 'ai-suggestion-*-explanation' -Name 'Offline mock explanation.*Offline mock example.' -LikeName

Click-Ui -Id study-rail-suggestions
Click-Ui -Name 'Request suggestions' -Type Button
Read-ApprovedResult 'Find phrases (paid)'
$null = Wait-Ui -Id 'ai-suggestion-*-meaning' -Name '模擬の語義'
Click-Ui -Name 'Save to candidates' -Type Button
$null = Wait-Ui -Name 'Saved to candidates' -Type Button
Assert-UiSendCount 4 4
