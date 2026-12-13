Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class SurtitleCaptionWindow {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct Point { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)]
    public struct GuiThreadInfo {
        public uint cbSize, flags;
        public IntPtr hwndActive, hwndFocus, hwndCapture, hwndMenuOwner, hwndMoveSize, hwndCaret;
        public Rect rcCaret;
    }
    [DllImport("user32.dll", SetLastError=true)] static extern bool GetGUIThreadInfo(uint thread, ref GuiThreadInfo info);
    public static GuiThreadInfo InputState(uint thread) {
        var info = new GuiThreadInfo { cbSize = (uint)Marshal.SizeOf<GuiThreadInfo>() };
        if (!GetGUIThreadInfo(thread, ref info))
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        return info;
    }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out Point point);
    [DllImport("user32.dll")] public static extern IntPtr WindowFromPhysicalPoint(Point point);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int x, int y, int width, int height, uint flags);
    [DllImport("user32.dll", EntryPoint="SendMessageTimeoutW")]
    static extern IntPtr SendMessageTimeout(IntPtr hwnd, uint message, UIntPtr wParam, IntPtr lParam,
        uint flags, uint timeout, out IntPtr result);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr hwnd, uint attribute, out int value, uint size);
    public static bool Resize(IntPtr hwnd, Rect bounds) {
        return SetWindowPos(hwnd, IntPtr.Zero, bounds.Left, bounds.Top, bounds.Right - bounds.Left,
            bounds.Bottom - bounds.Top, 0x0014 /* SWP_NOZORDER | SWP_NOACTIVATE */);
    }
    public static bool IsDark(IntPtr hwnd) {
        int result = DwmGetWindowAttribute(hwnd, 20 /* DWMWA_USE_IMMERSIVE_DARK_MODE */, out int dark, sizeof(int));
        if (result < 0) Marshal.ThrowExceptionForHR(result);
        return dark != 0;
    }
    public static long HitTest(IntPtr hwnd, Point point) {
        var coordinates = new IntPtr((point.Y << 16) | (ushort)point.X);
        if (SendMessageTimeout(hwnd, 0x0084 /* WM_NCHITTEST */, UIntPtr.Zero, coordinates,
                2 /* SMTO_ABORTIFHUNG */, 1000, out var result) == IntPtr.Zero)
            throw new InvalidOperationException("The caption fixture did not respond to WM_NCHITTEST.");
        return result.ToInt64();
    }
}
'@

function Assert-UiCaptionHit([IntPtr]$Handle, [double]$X, [double]$Y, [int]$Expected, [string]$Label) {
    $point = [SurtitleCaptionWindow+Point]::new()
    $point.X = [int][Math]::Round($X)
    $point.Y = [int][Math]::Round($Y)
    if ([SurtitleUiDesktop]::GetForegroundWindow() -ne $Handle -or
        [SurtitleCaptionWindow]::WindowFromPhysicalPoint($point) -ne $Handle -or
        ![SurtitleUiDesktop]::SetCursorPos($point.X, $point.Y)) {
        throw "$Label is not a pointer target on the foreground fixture."
    }
    $null = Wait-UiState {
        [SurtitleUiDesktop]::GetForegroundWindow() -eq $Handle -and
            [SurtitleCaptionWindow]::WindowFromPhysicalPoint($point) -eq $Handle -and
            [SurtitleCaptionWindow]::HitTest($Handle, $point) -eq $Expected
    } "$Label to return WM_NCHITTEST $Expected" 3
}

function Assert-UiCaptionDrag($Window, [string]$Id) {
    $handle = [IntPtr]$Window.Current.NativeWindowHandle
    $bounds = (Wait-Ui -Root $Window -Id $Id -Enabled -Seconds 5).Current.BoundingRectangle
    $before = [SurtitleCaptionWindow+Rect]::new()
    if (![SurtitleCaptionWindow]::GetWindowRect($handle, [ref]$before)) { throw "Cannot locate $Id." }
    $x = [int]($bounds.Left + $bounds.Width / 2)
    $y = [int]($bounds.Top + $bounds.Height / 2)
    $ownerId = 0
    $thread = [SurtitleUiDesktop]::GetWindowThreadProcessId($handle, [ref]$ownerId)
    $dpi = [SurtitleUiDesktop]::GetDpiForWindow($handle)
    if (!$thread -or $ownerId -ne $script:UiApp.Id -or !$dpi) { throw "Invalid caption window for $Id." }
    $screen = [Windows.Forms.Screen]::FromHandle($handle).WorkingArea
    $direction = if ($x -lt $screen.Left + $screen.Width / 2) { 1 } else { -1 }
    $nudge = $direction * [int][Math]::Round(12 * $dpi / 96.0)
    $pastSnapZone = $direction * [int][Math]::Round(64 * $dpi / 96.0)
    $offset = 0
    $timeout = [TimeSpan]::FromSeconds(3)
    $after = [SurtitleCaptionWindow+Rect]::new()
    $stage = 'hit test'
    $dragError = $null
    try {
        Assert-UiCaptionHit $handle $x $y 1 $Id
        $stage = 'mouse capture'
        $clock = [Diagnostics.Stopwatch]::StartNew()
        [SurtitleUiDesktop]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
        try {
            while ($true) {
                if ($clock.Elapsed -ge $timeout) { throw "Timed out waiting for $stage." }
                if ([SurtitleUiDesktop]::GetForegroundWindow() -ne $handle) { throw 'Lost the foreground window.' }
                $state = [SurtitleCaptionWindow]::InputState($thread)
                if ($state.hwndMoveSize -eq $handle) { break }
                if ($state.hwndCapture -eq $handle) {
                    $stage = 'native move loop'
                    # Both the client and Windows can require motion before starting a drag.
                    $offset = if ($offset -eq $nudge) { 2 * $nudge } else { $nudge }
                    if (![SurtitleUiDesktop]::SetCursorPos($x + $offset, $y)) { throw 'Cannot start the drag.' }
                }
                Start-Sleep -Milliseconds 16
            }
            $stage = 'move past snap zone'
            if (![SurtitleUiDesktop]::SetCursorPos($x + $offset + $pastSnapZone, $y)) { throw 'Cannot move the pointer.' }
            # Outline-only desktops commit the new rectangle on button release.
            while ([Windows.Forms.SystemInformation]::DragFullWindows -and $clock.Elapsed -lt $timeout) {
                if ([SurtitleCaptionWindow]::GetWindowRect($handle, [ref]$after) -and
                    [Math]::Abs($after.Left - $before.Left) -gt 4) { break }
                Start-Sleep -Milliseconds 16
            }
        } finally {
            [SurtitleUiDesktop]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
        }
        $stage = 'window position after release'
        do {
            $moved = [SurtitleCaptionWindow]::InputState($thread).hwndMoveSize -ne $handle -and
                [SurtitleCaptionWindow]::GetWindowRect($handle, [ref]$after) -and
                [Math]::Abs($after.Left - $before.Left) -gt 4
            if ($moved) { break }
            Start-Sleep -Milliseconds 16
        } while ($clock.Elapsed -lt $timeout)
        if (!$moved) { throw "Timed out waiting for a window move from $Id." }
        $stage = 'window restoration'
    } catch {
        $dragError = $_.Exception.Message
    } finally {
        $position = if ([SurtitleCaptionWindow]::GetWindowRect($handle, [ref]$after)) {
            "($($after.Left),$($after.Top))"
        } else { 'unavailable' }
        if (![SurtitleCaptionWindow]::Resize($handle, $before)) { $dragError += ' Cannot restore window.' }
    }
    if ($dragError) {
        throw "Dragging $Id failed during $stage at $dpi DPI. Before ($($before.Left),$($before.Top)), after $position. $dragError"
    }
}

function Test-UiCaption {
    $window = Get-AppWindow
    Set-UiForeground $window
    $handle = [IntPtr]$window.Current.NativeWindowHandle
    $original = [SurtitleCaptionWindow+Rect]::new()
    $client = [SurtitleUiDesktop+Rect]::new()
    $cursor = [SurtitleCaptionWindow+Point]::new()
    $dpi = [SurtitleUiDesktop]::GetDpiForWindow($handle)
    if (!$dpi -or ![SurtitleCaptionWindow]::GetWindowRect($handle, [ref]$original) -or
        ![SurtitleUiDesktop]::GetClientRect($handle, [ref]$client) -or
        ![SurtitleCaptionWindow]::GetCursorPos([ref]$cursor)) {
        throw 'Cannot measure the Surtitle caption fixture.'
    }
    $scale = $dpi / 96.0
    $horizontalFrame = $original.Right - $original.Left - $client.Right
    $verticalFrame = $original.Bottom - $original.Top - $client.Bottom
    $tabNames = [ordered]@{
        'nav-library' = 'Library|作品'
        'nav-cards' = 'Study notebook|学習ノート'
        'nav-review' = 'Review(?:, \d+ due)?|復習(?:、\d+件)?'
        'nav-settings' = 'Settings|設定'
    }
    try {
        foreach ($width in (Get-UiCaptionWidths $client.Right $dpi)) {
            $physicalWidth = [int][Math]::Round($width * $scale)
            $target = [SurtitleCaptionWindow+Rect]::new()
            $target.Left = $original.Left
            $target.Top = $original.Top
            $target.Right = $target.Left + $physicalWidth + $horizontalFrame
            $target.Bottom = $target.Top + [int][Math]::Round(600 * $scale) + $verticalFrame
            if (![SurtitleCaptionWindow]::Resize($handle, $target)) { throw "Cannot resize the Surtitle fixture to $width px." }
            $null = Wait-UiState {
                $actual = [SurtitleUiDesktop+Rect]::new()
                [SurtitleUiDesktop]::GetClientRect($handle, [ref]$actual) -and
                    $actual.Right -eq $physicalWidth -and
                    (Find-Ui -Root $window -Id nav-activity -Enabled) -and
                    (Find-Ui -Root $window -Id theme-toggle -Enabled) -and
                    !(Find-Ui -Root $window -Id title-bar-more)
            } "the $width px caption layout" 5

            $origin = [SurtitleUiDesktop+Point]::new()
            if (![SurtitleUiDesktop]::ClientToScreen($handle, [ref]$origin)) { throw 'Cannot locate the caption in screen coordinates.' }
            $right = $origin.X + $physicalWidth
            $captionButtonsLeft = $right - 3 * 46 * $scale
            $lastRight = $origin.X
            foreach ($id in $tabNames.Keys) {
                $tab = Wait-Ui -Id $id -Root $window -Enabled -Seconds 5
                $bounds = $tab.Current.BoundingRectangle
                if ($bounds.IsEmpty -or $bounds.Left -lt $lastRight -or $bounds.Right -gt $captionButtonsLeft -or
                    $bounds.Top -lt $origin.Y -or $bounds.Bottom -gt $origin.Y + 48 * $scale + 1) {
                    throw "$id is outside its caption position at $width px: $bounds"
                }
                if ($bounds.Width -le 40 * $scale -or [Math]::Abs($bounds.Height - 36 * $scale) -gt 1) {
                    throw "$id does not have a label-sized target at $width px: $bounds"
                }
                $lastRight = $bounds.Right
                Click-Ui -Element $tab
                $selectedName = '^(?:' + $tabNames[$id] + ') \((?:Current page|現在のページ)\)$'
                $null = Wait-UiState {
                    $selected = Find-Ui -Id $id -Root $window
                    $selected -and $selected.Current.Name -match $selectedName
                } "$id to announce its full name and current-page state" 5
            }

            $activity = Wait-Ui -Id nav-activity -Root $window -Enabled -Seconds 5
            $theme = Wait-Ui -Id theme-toggle -Type Button -Root $window -Enabled -Seconds 5
            if ($theme.Current.Name -notin 'Toggle theme', 'テーマを切り替える') {
                throw "The caption theme button has an unexpected name: $($theme.Current.Name)"
            }
            $back = Find-Ui -Id back-to-study -Root $window
            $firstUtility = if ($back) { $back } else { $activity }
            $drag = (Wait-Ui -Id title-bar-drag -Root $window -Seconds 5).Current.BoundingRectangle
            $notices = Wait-Ui -Id notifications -Root $window -Type Button -Enabled -Seconds 5
            $slot = $notices.Current.BoundingRectangle
            if ($drag.IsEmpty -or $drag.Left -lt $lastRight -or $drag.Width -lt 16 * $scale - 1 -or
                $drag.Right -gt $slot.Left + 1 -or $slot.Width -lt 36 * $scale - 1 -or
                $slot.Width -gt 320 * $scale + 1 -or $slot.Right -gt $firstUtility.Current.BoundingRectangle.Left + 1) {
                throw "Invalid drag and notification bounds at $width px. Drag $drag, notifications $slot."
            }
            Assert-UiCaptionHit $handle ($drag.Left + $drag.Width / 2) ($origin.Y + 24 * $scale) 2 'central drag gap'
            Assert-UiCaptionHit $handle ($slot.Left + $slot.Width / 2) ($slot.Top + $slot.Height / 2) 1 'notifications'

            $utilityRight = $slot.Right
            foreach ($button in (@($back, $activity, $theme) | Where-Object { $_ })) {
                $bounds = $button.Current.BoundingRectangle
                $id = $button.Current.AutomationId
                if ($bounds.IsEmpty -or $bounds.Left -lt $utilityRight -or $bounds.Right -gt $captionButtonsLeft + 1 -or
                    $bounds.Top -lt $origin.Y -or $bounds.Bottom -gt $origin.Y + 48 * $scale + 1) {
                    throw "$id overlaps another caption region at $width px: $bounds"
                }
                if ($width -eq 840 -and ([Math]::Abs($bounds.Width - 36 * $scale) -gt 1 -or
                    [Math]::Abs($bounds.Height - 36 * $scale) -gt 1)) {
                    throw "$id does not occupy a 36 px icon target at $width px: $bounds"
                }
                Assert-UiCaptionHit $handle ($bounds.Left + $bounds.Width / 2) ($bounds.Top + $bounds.Height / 2) 1 $id
                $utilityRight = $bounds.Right
            }
            Assert-UiCaptionHit $handle ($right - 115 * $scale) ($origin.Y + 16 * $scale) 8 'native minimize button'
            Assert-UiCaptionHit $handle ($right - 69 * $scale) ($origin.Y + 16 * $scale) 9 'native maximize button'
            Assert-UiCaptionHit $handle ($right - 23 * $scale) ($origin.Y + 16 * $scale) 20 'native close button'
            Assert-UiCaptionHit $handle ($right - 23 * $scale) ($origin.Y + 40 * $scale) 2 'drag strip below the caption buttons'

            $initialDark = [SurtitleCaptionWindow]::IsDark($handle)
            foreach ($id in 'home-brand','nav-library','nav-cards','nav-review','nav-settings','notifications','nav-activity','theme-toggle') {
                Assert-UiCaptionDrag $window $id
                $current = (Wait-Ui -Id nav-settings -Root $window -Seconds 5).Current.Name
                if ($current -notmatch '\((Current page|現在のページ)\)$' -or
                    (Find-Ui -Id notification-history -Root $window) -or (Find-Ui -Id activity-close -Root $window) -or
                    [SurtitleCaptionWindow]::IsDark($handle) -ne $initialDark) {
                    throw "Dragging $id activated a caption action."
                }
            }
            Click-Ui -Id notifications -Physical
            $null = Wait-Ui -Id notification-history -Seconds 5
            Click-Ui -Id notifications -Physical
            Wait-UiGone -Id notification-history -Seconds 5

            Click-Ui -Element $activity
            $null = Wait-Ui -Id activity-close -Root $window -Enabled -Seconds 5
            Click-Ui -Id nav-activity -Root $window -Seconds 5
            Wait-UiGone -Id activity-close -Root $window -Seconds 5

            Click-Ui -Element $theme
            $null = Wait-UiState { [SurtitleCaptionWindow]::IsDark($handle) -ne $initialDark } 'the direct Theme button to switch themes' 5
            Click-Ui -Id theme-toggle -Root $window -Seconds 5
            $null = Wait-UiState { [SurtitleCaptionWindow]::IsDark($handle) -eq $initialDark } 'the direct Theme button to restore the starting theme' 5
            Write-Host "Four caption tabs, direct Activity and Theme, and native hit targets verified at $width px ($dpi dpi)."
        }
    } finally {
        $null = [SurtitleCaptionWindow]::Resize($handle, $original)
        if ([SurtitleUiDesktop]::GetForegroundWindow() -eq $handle) {
            $null = [SurtitleUiDesktop]::SetCursorPos($cursor.X, $cursor.Y)
        }
    }
}
