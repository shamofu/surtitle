[CmdletBinding()]
param(
    [Parameter(Mandatory)][int]$AppProcessId,
    [Parameter(Mandatory)][string]$FixtureExe,
    [Parameter(Mandatory)][string]$EvidenceDir,
    [long]$CandidateWindowHandle = 0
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
    $size = $window.Current.BoundingRectangle
    $null = Save-UiWindowImage ([IntPtr]$window.Current.NativeWindowHandle) $size.Width $size.Height $Stem
}

function Save-UiWindowImage([IntPtr]$Handle, [int]$Width, [int]$Height, [string]$Stem, [int]$Flags = 2) {
    if ($Width -le 0 -or $Height -le 0 -or $Width -gt 8192 -or $Height -gt 8192) { return $false }
    $bitmap = [Drawing.Bitmap]::new($Width, $Height)
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    $dc = $graphics.GetHdc()
    try {
        if ([SurtitleUiDesktop]::PrintWindow($Handle, $dc, $Flags)) {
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

if ($CandidateWindowHandle) {
    $handle = [IntPtr]$CandidateWindowHandle
    $ownerId = 0
    $null = [SurtitleUiDesktop]::GetWindowThreadProcessId($handle, [ref]$ownerId)
    $rect = [SurtitleUiDesktop+Rect]::new()
    if ($ownerId -ne $AppProcessId -or ![SurtitleUiDesktop]::IsWindowVisible($handle) -or
        ![SurtitleUiDesktop]::GetClientRect($handle, [ref]$rect)) {
        throw 'The fixture main window is unavailable for candidate capture.'
    }
    # PW_RENDERFULLCONTENT | PW_CLIENTONLY matches the WGC client-area image.
    if (!(Save-UiWindowImage $handle $rect.Right $rect.Bottom 'candidate-before-save' 3)) {
        throw 'Could not capture the candidate window image.'
    }
} else {
    Save-UiFailureEvidence
}
