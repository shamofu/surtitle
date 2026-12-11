function Set-CompactStudyWindow {
    if (!('SurtitleStudyWindowMetrics' -as [type])) {
        Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class SurtitleStudyWindowMetrics {
    [StructLayout(LayoutKind.Sequential)]
    public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
}
'@
    }
    $window = Wait-UiState { Get-AppWindow } 'the main window to resize'
    $hwnd = [IntPtr]$window.Current.NativeWindowHandle
    $scale = [SurtitleStudyWindowMetrics]::GetDpiForWindow($hwnd) / 96.0
    $client = [SurtitleStudyWindowMetrics+Rect]::new()
    if (!$scale -or ![SurtitleStudyWindowMetrics]::GetClientRect($hwnd, [ref]$client)) {
        throw 'Could not measure the Surtitle client area.'
    }
    $outer = $window.Current.BoundingRectangle
    $transform = $window.GetCurrentPattern([Windows.Automation.TransformPattern]::Pattern)
    $width = [Math]::Round(840 * $scale)
    $height = [Math]::Round(443 * $scale)
    $transform.Resize($width + $outer.Width - $client.Right, $height + $outer.Height - $client.Bottom)
    $null = Wait-UiState {
        [SurtitleStudyWindowMetrics]::GetClientRect($hwnd, [ref]$client) -and
            $client.Right -ge $width -and $client.Right -le $width + 2 -and
            [Math]::Abs($client.Bottom - $height) -le 2
    } 'an 840 by 443 logical pixel client area'
}

function Test-UiFaultRecovery {
    Start-UiApp -AiScenario 'hold-response'
    Set-CompactStudyWindow
    Open-UiTranscriptionReview
    $null = Wait-Ui -Name Watch -Type Button
    Click-Ui -Id 'approve-ai-quote'
    $null = Wait-Ui -Id 'ai-stage-running' -Enabled

    # Terminate the owned fixture process only after dispatch is durable. Killing
    # it during audio preparation or before dispatch would test a different outcome.
    $probe = @'
import pathlib, sqlite3, sys
uri = pathlib.Path(sys.argv[1], "data-v1", "ai-usage.sqlite").as_uri() + "?mode=ro"
with sqlite3.connect(uri, uri=True) as db:
    print(db.execute("SELECT count(*) FROM ai_attempts WHERE state='reserved' AND dispatched_at_ms IS NOT NULL").fetchone()[0])
'@
    $null = Wait-UiState {
        (& python -c $probe $script:ProfileDir) -eq '1'
    } 'the first approved mock send to be waiting for a response' 20
    $script:UiApp.Kill($true)
    if (!$script:UiApp.WaitForExit(10000)) { throw 'The interrupted fixture process did not exit.' }

    Start-UiApp -AiScenario 'success'
    Set-CompactStudyWindow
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
