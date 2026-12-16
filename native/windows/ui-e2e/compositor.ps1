Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class SurtitleCompositorProbe {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct Point { public int X, Y; }
    delegate bool ChildCallback(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr parent, ChildCallback callback, IntPtr data);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out Point point);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPhysicalPoint(Point point);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr window, StringBuilder name, int size);
    [DllImport("user32.dll")] static extern int GetWindowRgn(IntPtr window, IntPtr region);
    [DllImport("gdi32.dll")] static extern IntPtr CreateRectRgn(int x1, int y1, int x2, int y2);
    [DllImport("gdi32.dll")] static extern bool PtInRegion(IntPtr region, int x, int y);
    [DllImport("gdi32.dll")] static extern bool DeleteObject(IntPtr region);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr window, IntPtr after, int x, int y, int w, int h, uint flags);
    public static void SetFixtureTopmost(IntPtr window, uint pid, bool topmost) {
        GetWindowThreadProcessId(window, out uint owner);
        if (owner != pid || !SetWindowPos(window, new IntPtr(topmost ? -1 : -2), 0, 0, 0, 0,
                0x0013 /* SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE */))
            throw new InvalidOperationException("Could not set the fixture window's z-order.");
    }
    public static string DescribePoint(Point point) {
        IntPtr hit = WindowFromPhysicalPoint(point);
        var name = new StringBuilder(64);
        GetClassName(hit, name, name.Capacity);
        return $"HWND={hit}, class={name}";
    }
    public static bool IsVideoColor(byte r, byte g, byte b) =>
        Math.Max(r, Math.Max(g, b)) - Math.Min(r, Math.Min(g, b)) >= 45;

    public static IntPtr VideoWindow(IntPtr parent) {
        IntPtr result = IntPtr.Zero;
        EnumChildWindows(parent, (window, unused) => {
            var name = new StringBuilder(32);
            GetClassName(window, name, name.Capacity);
            if (!IsWindowVisible(window) || !string.Equals(name.ToString(), "Static", StringComparison.OrdinalIgnoreCase) ||
                !GetWindowRect(window, out Rect rect) || rect.Right - rect.Left < 100) return true;
            result = window;
            return false;
        }, IntPtr.Zero);
        return result;
    }
    public static bool VideoContains(IntPtr video, int x, int y) {
        if (!IsWindowVisible(video) || !GetWindowRect(video, out Rect r) ||
            x < r.Left || x >= r.Right || y < r.Top || y >= r.Bottom) return false;
        IntPtr region = CreateRectRgn(0, 0, 0, 0);
        if (region == IntPtr.Zero) throw new InvalidOperationException("Could not query the child video region.");
        try { return GetWindowRgn(video, region) == 0 || PtInRegion(region, x - r.Left, y - r.Top); }
        finally { DeleteObject(region); }
    }
}
'@

function Save-UiCompositorImage([IntPtr]$Handle, [string]$Stem) {
    $client = [SurtitleUiDesktop+Rect]::new()
    if (![SurtitleUiDesktop]::GetClientRect($Handle, [ref]$client)) { throw 'Cannot measure the compositor fixture client.' }
    $null = Save-UiClientImage $Handle $client.Right $client.Bottom $Stem
    Join-Path $script:EvidenceDir "$Stem.png"
}

function Measure-UiVideoViewport($Origin, $Viewport, [string]$ImagePath) {
    $image = [Drawing.Bitmap]::new($ImagePath)
    try {
        $client = [Windows.Rect]::new($Origin.X, $Origin.Y, $image.Width, $image.Height)
        $visible = [Windows.Rect]::Intersect($Viewport, $client)
        $sampleCount = 0
        $colored = 0
        if (!$visible.IsEmpty) {
            $left = [int][Math]::Ceiling($visible.Left - $Origin.X)
            $top = [int][Math]::Ceiling($visible.Top - $Origin.Y)
            $right = $visible.Right - $Origin.X
            $bottom = $visible.Bottom - $Origin.Y
            for ($y = $top + 4; $y -lt $bottom; $y += 8) {
                for ($x = $left + 4; $x -lt $right; $x += 8) {
                    $pixel = $image.GetPixel($x, $y)
                    $sampleCount++
                    if ([SurtitleCompositorProbe]::IsVideoColor($pixel.R, $pixel.G, $pixel.B)) { $colored++ }
                }
            }
        }
        # The compositor fixture uses testsrc2. Its color bars distinguish video
        # from a black viewport even when playback is already paused at zero.
        $ratio = if ($sampleCount) { $colored / $sampleCount } else { 0 }
        [pscustomobject]@{
            SampleCount = $sampleCount
            Colored = $colored
            Ratio = $ratio
            Rendered = $colored -ge 64 -and $ratio -ge 0.25
        }
    } finally { $image.Dispose() }
}

function Wait-UiCompositorVideoImage([IntPtr]$Handle, $Origin, $Viewport, [string]$Mode, [int]$Seconds = 25) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $progress = @{ Attempts = 0 }
    try {
        $path = Wait-UiState {
            $progress.Attempts++
            $progress.Samples = $null
            $candidate = Save-UiCompositorImage $Handle "$Mode-before"
            $frame = Measure-UiVideoViewport $Origin $Viewport $candidate
            $progress.Samples = 'colored {0}/{1} ({2:P1})' -f $frame.Colored, $frame.SampleCount, $frame.Ratio
            if ($frame.Rendered) { $candidate }
        } "the first $Mode video frame" $Seconds
    } catch {
        if (!$progress.Samples -or $script:UiApp.HasExited) { throw }
        throw "$_. Captures: $($progress.Attempts) in $($timer.ElapsedMilliseconds) ms, $($progress.Samples)."
    }
    Write-Host "$Mode first frame. Captures: $($progress.Attempts) in $($timer.ElapsedMilliseconds) ms, $($progress.Samples)."
    return $path
}

function Test-UiCompositorVideoPoint($Video, [IntPtr]$VideoWindow, [Windows.Point]$Point) {
    $hit = [Windows.Automation.AutomationElement]::FromPoint($Point)
    while ($hit -and $hit.Current.ProcessId -eq $script:UiApp.Id) {
        if ([Windows.Automation.Automation]::Compare($hit, $Video)) { return $true }
        $hit = [Windows.Automation.TreeWalker]::RawViewWalker.GetParent($hit)
    }
    # UIA can resolve an exposed native video child independently of the GPUI tree.
    return $VideoWindow -ne [IntPtr]::Zero -and $Video.Current.BoundingRectangle.Contains($Point) -and
        [SurtitleCompositorProbe]::VideoContains($VideoWindow, [int]$Point.X, [int]$Point.Y)
}

function Find-UiCompositorVideoPoint($Video, [IntPtr]$VideoWindow) {
    $bounds = $Video.Current.BoundingRectangle
    foreach ($horizontal in .12, .20, .28) {
        foreach ($vertical in .22, .38, .58, .74) {
            $point = [Windows.Point]::new(
                [int]($bounds.Left + $bounds.Width * $horizontal),
                [int]($bounds.Top + $bounds.Height * $vertical))
            if (Test-UiCompositorVideoPoint $Video $VideoWindow $point) { return $point }
        }
    }
    throw 'Cannot find a physical point on the unobstructed player viewport.'
}

function Click-UiCompositorVideoPoint($Window, $Video, [IntPtr]$VideoWindow, [Windows.Point]$Target, [switch]$Blocked) {
    $handle = [IntPtr]$Window.Current.NativeWindowHandle
    $point = [SurtitleCompositorProbe+Point]::new()
    $point.X = [int]$Target.X
    $point.Y = [int]$Target.Y
    if ([SurtitleUiDesktop]::ForegroundPid() -ne $script:UiApp.Id -or
        ![SurtitleUiDesktop]::OwnsPoint($handle, $point.X, $point.Y) -or
        ![SurtitleUiDesktop]::SetCursorPos($point.X, $point.Y)) {
        throw 'The foreground fixture does not own the intended click point.'
    }
    if ($Blocked) {
        $hit = [Windows.Automation.AutomationElement]::FromPoint($Target)
        if (!$hit -or $hit.Current.ProcessId -ne $script:UiApp.Id) { throw 'No owned accessibility element covers the blocked click point.' }
        while ($hit -and $hit.Current.ProcessId -eq $script:UiApp.Id) {
            if ($hit.Current.ControlType.ProgrammaticName -notin 'ControlType.Window', 'ControlType.Pane', 'ControlType.Group', 'ControlType.Text', 'ControlType.Custom') {
                throw "The blocked click would hit an interactive element: $($hit.Current.ControlType.ProgrammaticName) '$($hit.Current.Name)'."
            }
            $hit = [Windows.Automation.TreeWalker]::RawViewWalker.GetParent($hit)
        }
    } elseif (!(Test-UiCompositorVideoPoint $Video $VideoWindow $Target)) {
        throw 'The intended click point no longer belongs to the player viewport.'
    }
    $cursor = [SurtitleCompositorProbe+Point]::new()
    if (![SurtitleCompositorProbe]::GetCursorPos([ref]$cursor) -or
        $cursor.X -ne $point.X -or $cursor.Y -ne $point.Y -or
        ![SurtitleUiDesktop]::OwnsPoint($handle, $point.X, $point.Y) -or
        [SurtitleUiDesktop]::ForegroundPid() -ne $script:UiApp.Id) {
        throw 'The verified physical click target changed before input was sent.'
    }
    [SurtitleUiDesktop]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
    [SurtitleUiDesktop]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
}

function Get-UiCompositorPlaybackPosition {
    $slider = Find-Ui -Name 'Playback position' -Type Slider
    if ($slider) {
        return $slider.GetCurrentPattern([Windows.Automation.RangeValuePattern]::Pattern).Current.Value
    }
}

function Get-UiCompositorOverlayPoint([Windows.Rect]$Bounds, $Viewport, $ChildBounds) {
    $target = $Bounds
    if ($null -ne $Viewport) {
        $target = [Windows.Rect]::Intersect($Viewport, $Bounds)
        if ($null -ne $ChildBounds) {
            $target = [Windows.Rect]::Intersect($target, $ChildBounds)
        }
        if ($target.Width -lt 12 -or $target.Height -lt 12) {
            throw "The playback setting must be an interactive overlay over the video. Control=$Bounds viewport=$Viewport child=$ChildBounds overlap=$target."
        }
    }
    $point = [SurtitleCompositorProbe+Point]::new()
    $point.X = [int]($target.Left + $target.Width / 2)
    $point.Y = [int]($target.Top + $target.Height / 2)
    return $point
}

function Click-UiCompositorOverlay($Window, $Control, [IntPtr]$VideoWindow, $Viewport) {
    $handle = [IntPtr]$Window.Current.NativeWindowHandle
    $label = $Control.Current.Name
    $bounds = $Control.Current.BoundingRectangle
    if ($bounds.IsEmpty -or $Control.Current.IsOffscreen -or !$Control.Current.IsEnabled -or
        $Control.Current.ProcessId -ne $script:UiApp.Id) {
        throw "'$label' is not a visible, enabled fixture control with screen bounds."
    }
    $childBounds = if ($null -ne $Viewport -and $VideoWindow -ne [IntPtr]::Zero) {
        $rect = [SurtitleCompositorProbe+Rect]::new()
        if (![SurtitleCompositorProbe]::GetWindowRect($VideoWindow, [ref]$rect)) {
            throw "Cannot locate the child video HWND=$VideoWindow for '$label'."
        }
        [Windows.Rect]::new($rect.Left, $rect.Top, $rect.Right - $rect.Left, $rect.Bottom - $rect.Top)
    }
    $point = Get-UiCompositorOverlayPoint $bounds $Viewport $childBounds
    if ($null -ne $Viewport) {
        Write-Host "'$label' at ($($point.X),$($point.Y)). Control=$bounds viewport=$Viewport child=$childBounds."
    }
    # UIA can see through a GPUI popup. Verify the actual input HWND at the click point.
    try {
        $null = Wait-UiState {
            [SurtitleUiDesktop]::OverlayReceivesPoint($handle, $point.X, $point.Y) -and
                ![SurtitleCompositorProbe]::VideoContains($VideoWindow, $point.X, $point.Y)
        } "the fixture overlay to receive input at '$label'" 5
    } catch {
        $hit = [SurtitleCompositorProbe]::DescribePoint($point)
        $childContains = [SurtitleCompositorProbe]::VideoContains($VideoWindow, $point.X, $point.Y)
        throw "'$label' at ($($point.X),$($point.Y)) did not route to the overlay of HWND=$handle. $hit. Child HWND=$VideoWindow contains point: $childContains. $_"
    }
    $cursor = [SurtitleCompositorProbe+Point]::new()
    if ([SurtitleUiDesktop]::ForegroundPid() -ne $script:UiApp.Id -or
        ![SurtitleUiDesktop]::SetCursorPos($point.X, $point.Y) -or
        ![SurtitleCompositorProbe]::GetCursorPos([ref]$cursor) -or $cursor.X -ne $point.X -or $cursor.Y -ne $point.Y -or
        ![SurtitleUiDesktop]::OverlayReceivesPoint($handle, $point.X, $point.Y) -or
        [SurtitleCompositorProbe]::VideoContains($VideoWindow, $point.X, $point.Y)) {
        throw "The verified overlay target '$label' changed before input was sent."
    }
    [SurtitleUiDesktop]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
    [SurtitleUiDesktop]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
    return $point
}

function Assert-UiCompositorAdvancing([string]$Stage) {
    $before = Get-UiCompositorPlaybackPosition
    if ($null -eq $before) { throw "The playback position is unavailable during $Stage." }
    $after = Wait-UiState {
        $position = Get-UiCompositorPlaybackPosition
        if ($null -ne $position -and $position -gt $before) { $position }
    } "the playback clock to advance during $Stage" 5
    Write-Host "Playback clock advanced during ${Stage}: $before -> $after."
}

function Test-UiCompositorPlaying([string]$Mode, $Window, [IntPtr]$VideoWindow) {
    $handle = [IntPtr]$Window.Current.NativeWindowHandle
    $cursor = [SurtitleCompositorProbe+Point]::new()
    if (![SurtitleCompositorProbe]::GetCursorPos([ref]$cursor)) { throw 'Cannot save the pointer position.' }
    try {
        Set-UiForeground $Window
        $video = Wait-Ui -Id player-viewport
        $point = Find-UiCompositorVideoPoint $video $VideoWindow
        Click-UiCompositorVideoPoint $Window $video $VideoWindow $point
        $null = Wait-Ui -Id play-toggle -Name Pause -Seconds 5
        Assert-UiCompositorAdvancing "$Mode before opening playback settings"

        Click-Ui -Name 'Playback settings' -Type Button -Physical
        $preview = Wait-Ui -Name 'Preview next' -Type TabItem -Enabled -Seconds 5
        $null = Save-UiCompositorImage $handle "$Mode-playing-settings"
        $settingPoint = Click-UiCompositorOverlay $Window $preview $VideoWindow -Viewport $video.Current.BoundingRectangle
        $null = Wait-UiState {
            $settings = Get-Content (Join-Path $script:ProfileDir 'preferences.json') -Raw | ConvertFrom-Json
            $settings.settings.captionGapMode -eq 'preview'
        } 'the clicked playback setting to persist' 5
        Assert-UiCompositorAdvancing "$Mode with playback settings open"
        Send-UiKeys '{ESC}'
        Wait-UiGone -Name 'Preview next' -Type TabItem -Seconds 5
        if ($VideoWindow -ne [IntPtr]::Zero) {
            $null = Wait-UiState {
                [SurtitleCompositorProbe]::VideoContains($VideoWindow, $settingPoint.X, $settingPoint.Y)
            } "the native child region to reopen at the former playback setting ($($settingPoint.X),$($settingPoint.Y))" 5
            Write-Host "The child video region cleared at ($($settingPoint.X),$($settingPoint.Y)) for playback settings and reopened on Escape."
        }

        Click-Ui -Id study-manage-media -Physical
        $null = Wait-Ui -Id media-relink -Enabled -Seconds 5
        $null = Save-UiCompositorImage $handle "$Mode-playing-media"
        $remove = Wait-Ui -Id remove-media -Enabled -Seconds 5
        $null = Click-UiCompositorOverlay $Window $remove $VideoWindow
        $null = Wait-Ui -Id confirm-media-change -Enabled -Seconds 5
        $null = Save-UiCompositorImage $handle "$Mode-playing-confirmation"
        if ($VideoWindow -ne [IntPtr]::Zero -and
            [SurtitleCompositorProbe]::VideoContains($VideoWindow, [int]$point.X, [int]$point.Y)) {
            throw 'The child window still covers the playback input point under confirmation.'
        }
        Click-UiCompositorVideoPoint $Window $video $VideoWindow $point -Blocked
        $null = Wait-Ui -Id confirm-media-change -Enabled -Seconds 5
        Assert-UiCompositorAdvancing "$Mode after a blocked video click during removal confirmation"
        $null = Wait-Ui -Id confirm-media-change -Enabled -Seconds 5

        Send-UiKeys '{ESC}'
        Wait-UiGone -Id confirm-media-change -Seconds 5
        $null = Wait-Ui -Id remove-media -Enabled -Seconds 5
        Send-UiKeys '{ESC}'
        Wait-UiGone -Id close-media -Seconds 5
        $null = Wait-Ui -Id play-toggle -Name Pause -Seconds 5
        Assert-UiCompositorAdvancing "$Mode after closing both modal layers"
        $video = Wait-Ui -Id player-viewport
        Click-UiCompositorVideoPoint $Window $video $VideoWindow $point
        $null = Wait-Ui -Id play-toggle -Name Play -Seconds 5
        Send-UiKeys ' '
        $null = Wait-Ui -Id play-toggle -Name Pause -Seconds 5
        Assert-UiCompositorAdvancing "$Mode after resuming with the keyboard"
        Click-UiCompositorVideoPoint $Window $video $VideoWindow $point
        $null = Wait-Ui -Id play-toggle -Name Play -Seconds 5
        Write-Host "$Mode video point ($($point.X),$($point.Y)): physical play/pause and Space worked again after the blocked confirmation click."
    } finally {
        if ([SurtitleUiDesktop]::ForegroundPid() -eq $script:UiApp.Id) {
            $null = [SurtitleUiDesktop]::SetCursorPos($cursor.X, $cursor.Y)
        }
    }
}

function Assert-UiVideoCoveredAndRestored($Mode, $Handle, $Origin, $Sample, $BeforePath, $DuringPath, $AfterPath) {
    $images = @($beforePath, $duringPath, $afterPath) | ForEach-Object { [Drawing.Bitmap]::new($_) }
    try {
        $sampleCount = 0
        $covered = 0
        $restored = 0
        for ($screenY = [int]$sample.Top + 3; $screenY -lt $sample.Bottom - 3; $screenY += 2) {
            for ($screenX = [int]$sample.Left + 3; $screenX -lt $sample.Right - 3; $screenX += 2) {
                $x = $screenX - $origin.X
                $y = $screenY - $origin.Y
                $before = $images[0].GetPixel($x, $y)
                if (![SurtitleCompositorProbe]::IsVideoColor($before.R, $before.G, $before.B)) { continue }
                $during = $images[1].GetPixel($x, $y)
                $after = $images[2].GetPixel($x, $y)
                $sampleCount++
                $difference = [Math]::Abs($before.R - $during.R) + [Math]::Abs($before.G - $during.G) + [Math]::Abs($before.B - $during.B)
                if ($difference -ge 65) { $covered++ }
                $difference = [Math]::Abs($before.R - $after.R) + [Math]::Abs($before.G - $after.G) + [Math]::Abs($before.B - $after.B)
                if ($difference -le 15) { $restored++ }
            }
        }
        Write-Host "$Mode at $([SurtitleUiDesktop]::GetDpiForWindow($handle)) dpi. Colored video samples $sampleCount, covered $covered, restored $restored."
        if ($sampleCount -lt 16 -or $covered -lt $sampleCount * 0.9 -or $restored -lt $sampleCount * 0.9) {
            throw 'The before, during and after captures do not prove video was covered and restored.'
        }
    } finally { $images | ForEach-Object Dispose }
}

function Test-UiCompositor([string]$Mode) {
    Click-Ui -Id library-empty-action
    Complete-FileDialog -Paths @($script:CompositorVideo)
    Assert-UiAtStart
    $window = Get-AppWindow
    $handle = [IntPtr]$window.Current.NativeWindowHandle
    # GPUI Fast uses owned windows for open popups. Raising the main window
    # during a capture would cover them, so establish z-order before opening.
    [SurtitleCompositorProbe]::SetFixtureTopmost($handle, $script:UiApp.Id, $true)
    try {
        # The popup is constrained by the work area. Align the fixture before measuring the video.
        $outer = $window.Current.BoundingRectangle
        $top = [Windows.Forms.Screen]::FromHandle($handle).WorkingArea.Top
        if ($outer.Top -gt $top) {
            $window.GetCurrentPattern([Windows.Automation.TransformPattern]::Pattern).Move($outer.Left, $top)
            $null = Wait-UiState { $window.Current.BoundingRectangle.Top -eq $top } 'the compositor fixture at the top of its work area' 5
        }
        Test-UiCompositorOverlays $Mode $window $handle
    } finally {
        if (!$script:UiApp.HasExited) {
            [SurtitleCompositorProbe]::SetFixtureTopmost($handle, $script:UiApp.Id, $false)
        }
    }
}

function Test-UiCompositorOverlays($Mode, $Window, $Handle) {
    Click-Ui -Id study-rail-tools
    $viewport = (Wait-Ui -Id player-viewport).Current.BoundingRectangle
    $origin = [SurtitleUiDesktop+Point]::new()
    if (![SurtitleUiDesktop]::ClientToScreen($handle, [ref]$origin)) { throw 'Cannot locate the compositor fixture client.' }

    $videoWindow = if ($Mode -eq 'child-video') {
        Wait-UiState {
            $video = [SurtitleCompositorProbe]::VideoWindow($handle)
            if ($video -ne [IntPtr]::Zero) { $video }
        } 'the visible child video surface'
    } else {
        [SurtitleCompositorProbe]::VideoWindow($handle)
    }
    if (($videoWindow -ne [IntPtr]::Zero) -ne ($Mode -eq 'child-video')) {
        throw "Unexpected visible child video HWND ($videoWindow) for $Mode."
    }
    $beforePath = Wait-UiCompositorVideoImage $handle $origin $viewport $Mode
    Click-Ui -Id study-manage-media
    $control = (Wait-Ui -Id media-relink -Enabled).Current.BoundingRectangle
    $sample = [Windows.Rect]::Intersect($viewport, $control)
    if ($sample.Width -lt 12 -or $sample.Height -lt 12) { throw 'The visible media controls must overlap the player.' }
    $x = [int]($sample.Left + $sample.Width / 2)
    $y = [int]($sample.Top + $sample.Height / 2)
    if ($Mode -eq 'child-video') {
        $null = Wait-UiState {
            ![SurtitleCompositorProbe]::VideoContains($videoWindow, $x, $y)
        } 'the native child region to clear beneath the modal control'
    }
    $duringPath = Save-UiCompositorImage $handle "$Mode-during"
    Click-Ui -Id close-media
    Wait-UiGone -Id close-media
    Assert-UiAtStart
    if ($Mode -eq 'child-video') {
        $null = Wait-UiState {
            [SurtitleCompositorProbe]::VideoContains($videoWindow, $x, $y)
        } 'the native child region to reopen after the modal closes'
    }
    $afterPath = Save-UiCompositorImage $handle "$Mode-after"

    Assert-UiVideoCoveredAndRestored "$Mode dialog" $handle $origin $sample $beforePath $duringPath $afterPath

    # Test the actual intersection with the video, including the native child input region.
    Set-UiForeground $window
    Click-Ui -Id notifications -Physical
    $history = Wait-Ui -Id notification-history
    $null = Wait-Ui -Root $history -Name '*Added 1 item*' -LikeName
    $sample = [Windows.Rect]::Intersect($viewport, $history.Current.BoundingRectangle)
    if ($sample.Width -lt 12 -or $sample.Height -lt 12) { throw 'Notification history must overlap the video.' }
    $target = [Windows.Point]::new([int]($sample.Left + $sample.Width / 2), [int]($sample.Top + $sample.Height / 2))
    if ($videoWindow -ne [IntPtr]::Zero) {
        $null = Wait-UiState {
            ![SurtitleCompositorProbe]::VideoContains($videoWindow, $target.X, $target.Y)
        } 'the child video to clear beneath notification history'
    }
    $opened = Save-UiCompositorImage $handle "$Mode-history"
    Click-UiCompositorVideoPoint $window (Wait-Ui -Id player-viewport) $videoWindow $target -Blocked
    $null = Wait-Ui -Id notification-history -Seconds 5
    $null = Wait-Ui -Id play-toggle -Name Play -Seconds 5
    Send-UiKeys '{ESC}'
    Wait-UiGone -Id notification-history -Seconds 5
    if ($videoWindow -ne [IntPtr]::Zero) {
        $null = Wait-UiState {
            [SurtitleCompositorProbe]::VideoContains($videoWindow, $target.X, $target.Y)
        } 'the native video to reopen beneath notification history'
    }
    $closed = Save-UiCompositorImage $handle "$Mode-history-closed"
    Assert-UiVideoCoveredAndRestored "$Mode history" $handle $origin $sample $afterPath $opened $closed
    Test-UiCompositorPlaying $Mode $window $videoWindow
}
