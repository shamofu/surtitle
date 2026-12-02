[CmdletBinding()]
param(
    [Parameter(Mandatory)][int]$AppProcessId,
    [Parameter(Mandatory)][string]$FixtureExe,
    [Parameter(Mandatory)][string]$EvidenceDir,
    [switch]$CandidateBeforeSave
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'driver.ps1')
$script:UiApp = Get-Process -Id $AppProcessId -ErrorAction Stop
if ($script:UiApp.Path -ne $FixtureExe) { throw 'Cannot capture a different process.' }

function Save-UiFailureEvidence {
    if (!$script:UiApp -or $script:UiApp.HasExited) { return }
    $window = Get-AppWindow
    if (!$window) { return }
    $fileDialog = Get-FileDialog
    if ($fileDialog) {
        # OS dialogs can show the runner's unrelated recently used files.
        $fileDialog.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition) |
            Where-Object { $_.Current.ControlType.ProgrammaticName -in 'ControlType.Edit','ControlType.ComboBox','ControlType.SplitButton','ControlType.Button' } |
            ForEach-Object { "$($_.Current.ControlType.ProgrammaticName) $($_.Current.AutomationId) | enabled=$($_.Current.IsEnabled)" } |
            Set-Content (Join-Path $script:EvidenceDir 'window.txt')
        return
    }
    $candidates = [Collections.Generic.List[Windows.Automation.AutomationElement]]::new()
    $candidates.Add($window)
    if ([SurtitleUiDesktop]::ForegroundPid() -eq $script:UiApp.Id) {
        $foreground = [SurtitleUiDesktop]::GetForegroundWindow()
        $active = [Windows.Automation.AutomationElement]::FromHandle($foreground)
        if ($active) { $candidates.Add($active) }
    }
    $isWindow = [Windows.Automation.PropertyCondition]::new(
        [Windows.Automation.AutomationElement]::ControlTypeProperty, [Windows.Automation.ControlType]::Window)
    foreach ($topLevel in Get-AppWindows) {
        foreach ($owned in $topLevel.FindAll([Windows.Automation.TreeScope]::Subtree, $isWindow)) {
            $candidates.Add($owned)
        }
    }
    $seen = [Collections.Generic.HashSet[int]]::new()
    foreach ($candidate in $candidates) {
        $c = $candidate.Current
        # Only named GPUI windows of the owned fixture, never Explorer, IME
        # popups or common dialogs. Keep one main and at most two dialog crops.
        if ($c.ProcessId -ne $script:UiApp.Id -or $c.Name -notmatch '^Surtitle(?:$| · )' -or
            ![SurtitleUiDesktop]::IsWindowVisible([IntPtr]$c.NativeWindowHandle) -or !$seen.Add($c.NativeWindowHandle)) { continue }
        $stem = if ($seen.Count -eq 1) { 'window' } else { "dialog-$($seen.Count - 1)" }
        Save-UiWindowSnapshot $candidate $stem
        if ($seen.Count -ge 3) { break }
    }
}

function Save-UiWindowSnapshot($Window, [string]$Stem) {
    $controls = $window.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition)
    & {
        "Window: $($window.Current.Name)"
        foreach ($element in $controls) {
            $c = $element.Current
            if ($c.IsPassword -or $c.ControlType.ProgrammaticName -eq 'ControlType.Edit') {
                "$($c.ControlType.ProgrammaticName) $($c.AutomationId)"
            } else {
                "$($c.ControlType.ProgrammaticName) $($c.AutomationId) | $($c.Name)"
            }
        }
    } | Set-Content -LiteralPath (Join-Path $script:EvidenceDir "$Stem.txt")
    $null = Save-UiWindowImage $Window $Stem
}

function Save-UiWindowImage($Window, [string]$Stem) {
    $size = $window.Current.BoundingRectangle
    if ($size.Width -le 0 -or $size.Height -le 0 -or $size.Width -gt 8192 -or $size.Height -gt 8192) { return $false }
    $bitmap = [Drawing.Bitmap]::new([int]$size.Width, [int]$size.Height)
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    $dc = $graphics.GetHdc()
    try {
        if ([SurtitleUiDesktop]::PrintWindow([IntPtr]$window.Current.NativeWindowHandle, $dc, 2)) {
            $graphics.ReleaseHdc($dc)
            $dc = [IntPtr]::Zero
            $bitmap.Save((Join-Path $script:EvidenceDir "$Stem.png"), [Drawing.Imaging.ImageFormat]::Png)
            return $true
        }
        return $false
    } finally {
        if ($dc -ne [IntPtr]::Zero) { $graphics.ReleaseHdc($dc) }
        $graphics.Dispose()
        $bitmap.Dispose()
    }
}

if ($CandidateBeforeSave) {
    $window = Get-AppWindow
    if (!$window -or $window.Current.ProcessId -ne $AppProcessId -or
        ![SurtitleUiDesktop]::IsWindowVisible([IntPtr]$window.Current.NativeWindowHandle)) {
        throw 'The fixture main window is unavailable for candidate capture.'
    }
    if (!(Save-UiWindowImage $window 'candidate-before-save')) { throw 'Could not capture the candidate window image.' }
} else {
    Save-UiFailureEvidence
}
