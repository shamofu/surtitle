function Test-UiFaultRecovery {
    Start-UiApp -AiScenario 'hold-response'
    Set-CompactUiWindow (Get-AppWindow)
    Open-UiTranscriptionReview
    $null = Wait-Ui -Name Watch -Type Button
    Click-Ui -Id 'approve-ai-quote'
    $null = Wait-Ui -Id 'ai-stage-running' -Enabled

    # Terminate the owned fixture process only after dispatch is durable. Killing
    # it during audio preparation or before dispatch would test a different outcome.
    $probe = @'
import pathlib, sqlite3, sys
uri = pathlib.Path(sys.argv[1], "data-v1", "vertex-usage.sqlite").as_uri() + "?mode=ro"
with sqlite3.connect(uri, uri=True) as db:
    print(db.execute("SELECT count(*) FROM ai_attempts WHERE state='reserved' AND dispatched_at_ms IS NOT NULL").fetchone()[0])
'@
    $null = Wait-UiState {
        (& python -c $probe $script:ProfileDir) -eq '1'
    } 'the first approved mock send to be waiting for a response' 20
    $script:UiApp.Kill($true)
    if (!$script:UiApp.WaitForExit(10000)) { throw 'The interrupted fixture process did not exit.' }

    Start-UiApp -AiScenario 'success'
    Set-CompactUiWindow (Get-AppWindow)
    Click-Ui -Id nav-activity -Enabled
    $unknown = Wait-Ui -Id 'unknown-state-*' -Name "Unknown outcome · $script:MainTitle · *" -LikeName
    $unknownId = $unknown.Current.AutomationId
    $acknowledge = Wait-Ui -Name 'Acknowledge outcome' -Type Button -Enabled
    Assert-UiSendCount 1 1
    Click-Ui -Element $acknowledge
    Wait-UiGone -Id $unknownId
    Assert-UiSendCount 1 1

    if (Find-Ui -Id 'activity-close') { Click-Ui -Id 'activity-close' }
    Restart-UiApp
    $null = Wait-Ui -Id 'study-*' -Name $script:MainTitle -Type Button
    Click-Ui -Id nav-activity -Enabled
    $null = Wait-Ui -Id 'activity-close' -Enabled
    if (Find-Ui -Name 'Acknowledge outcome' -Type Button) {
        throw 'Acknowledgement of the interrupted request did not survive restart.'
    }
    Assert-UiSendCount 1 1
    Click-Ui -Id 'activity-close'
    Stop-UiApp
}
