# Drive the external Windows process through the same UI Automation providers used
# by assistive technology. All searches and input are restricted to this process.
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class SurtitleUiDesktop {
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint first, uint second, bool attach);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern bool BringWindowToTop(IntPtr window);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window, out int pid);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr window);
    [StructLayout(LayoutKind.Sequential)]
    public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr window, out Rect rect);
    [StructLayout(LayoutKind.Sequential)]
    public struct Point { public int X, Y; }
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr window, ref Point point);
    [DllImport("user32.dll", EntryPoint="SendMessageTimeoutW")]
    static extern IntPtr SendMessageTimeout(IntPtr window, uint message, UIntPtr wParam, IntPtr lParam,
        uint flags, uint timeout, out UIntPtr result);
    public static bool RespondsToMessages(IntPtr window) {
        UIntPtr result;
        return SendMessageTimeout(window, 0, UIntPtr.Zero, IntPtr.Zero, 2, 1000, out result) != IntPtr.Zero;
    }
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
    [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr dialog, int id);
    [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr window);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    delegate bool EnumWindowCallback(IntPtr window, IntPtr data);
    [DllImport("user32.dll", SetLastError=true)] static extern bool EnumWindows(EnumWindowCallback callback, IntPtr data);
    [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr window, uint command);
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr window, uint flags);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr window, System.Text.StringBuilder text, int size);
    static int WindowPid(IntPtr window) {
        int pid = 0;
        if (window != IntPtr.Zero) GetWindowThreadProcessId(window, out pid);
        return pid;
    }
    [DllImport("user32.dll")] static extern IntPtr WindowFromPhysicalPoint(Point point);
    public static bool PopupAt(IntPtr main, int x, int y) {
        var hit = WindowFromPhysicalPoint(new Point { X = x, Y = y });
        if (hit == IntPtr.Zero || GetAncestor(hit, 3 /* GA_ROOTOWNER */) != main ||
            WindowPid(hit) != WindowPid(main)) return false;
        var name = new System.Text.StringBuilder(64);
        GetClassName(hit, name, name.Capacity);
        return name.ToString() == "GpuiFast::PopupInput";
    }
    public static bool OwnsPoint(IntPtr main, int x, int y) {
        var hit = WindowFromPhysicalPoint(new Point { X = x, Y = y });
        return hit != IntPtr.Zero && (GetAncestor(hit, 2 /* GA_ROOT */) == main || PopupAt(main, x, y));
    }
    public static bool OverlayReceivesPoint(IntPtr main, int x, int y) {
        return WindowFromPhysicalPoint(new Point { X = x, Y = y }) == main || PopupAt(main, x, y);
    }
    static object DescribeWindow(IntPtr window) {
        if (window == IntPtr.Zero) return null;
        int pid;
        uint thread = GetWindowThreadProcessId(window, out pid);
        var name = new System.Text.StringBuilder(256);
        GetClassName(window, name, name.Capacity);
        return new {
            hwnd = window.ToInt64(), processId = pid, threadId = thread, windowClass = name.ToString(),
            ownerHwnd = GetWindow(window, 4 /* GW_OWNER */).ToInt64(),
            visible = IsWindowVisible(window), enabled = IsWindowEnabled(window)
        };
    }
    // User32 metadata can be read even when the fixture's UIA provider stops responding.
    public static object SnapshotWindows(int fixturePid) {
        var foreground = DescribeWindow(GetForegroundWindow());
        var owned = new System.Collections.Generic.List<object>();
        if (!EnumWindows((window, unused) => {
            if (WindowPid(window) == fixturePid ||
                WindowPid(GetAncestor(window, 3 /* GA_ROOTOWNER */)) == fixturePid) {
                owned.Add(DescribeWindow(window));
            }
            return true;
        }, IntPtr.Zero)) throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        return new { foreground, fixtureWindows = owned };
    }
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr window, uint message, UIntPtr wParam, IntPtr lParam);
    public static bool PostMouseWheel(IntPtr window, short x, short y, short delta) {
        // WM_MOUSEWHEEL takes signed screen coordinates and a signed high-word delta.
        var point = new IntPtr((y << 16) | (ushort)x);
        var wheel = new UIntPtr((uint)(ushort)delta << 16);
        return PostMessage(window, 0x020A, wheel, point);
    }
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, int data, UIntPtr extra);
    [StructLayout(LayoutKind.Sequential)]
    struct Keyboard { public ushort key, scan; public uint flags, time; public UIntPtr extra; }
    [StructLayout(LayoutKind.Sequential)]
    struct Mouse { public int x, y; public uint data, flags, time; public UIntPtr extra; }
    [StructLayout(LayoutKind.Explicit)]
    struct Payload { [FieldOffset(0)] public Keyboard keyboard; [FieldOffset(0)] public Mouse mouse; }
    [StructLayout(LayoutKind.Sequential)]
    struct Input { public uint type; public Payload value; }
    [DllImport("user32.dll", SetLastError=true)]
    static extern uint SendInput(uint count, Input[] items, int size);
    public static void TypeUnicode(string text) {
        var keys = new Input[text.Length * 2];
        for (int i = 0; i < text.Length; i++) {
            keys[2*i].type = keys[2*i+1].type = 1;
            keys[2*i].value.keyboard.scan = keys[2*i+1].value.keyboard.scan = text[i];
            keys[2*i].value.keyboard.flags = 4;
            keys[2*i+1].value.keyboard.flags = 6;
        }
        if (SendInput((uint)keys.Length, keys, Marshal.SizeOf(typeof(Input))) != keys.Length)
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
    }
    public static int ForegroundPid() {
        int pid; GetWindowThreadProcessId(GetForegroundWindow(), out pid); return pid;
    }
    public static bool Activate(IntPtr window) {
        if (GetForegroundWindow() == window || SetForegroundWindow(window)) return true;
        int pid;
        uint current = GetCurrentThreadId(), active = GetWindowThreadProcessId(GetForegroundWindow(), out pid);
        if (active == 0 || current == active || !AttachThreadInput(current, active, true)) return false;
        try {
            BringWindowToTop(window);
            return SetForegroundWindow(window);
        } finally { AttachThreadInput(current, active, false); }
    }
}
'@
$null = [SurtitleUiDesktop]::SetThreadDpiAwarenessContext([IntPtr](-4))

function Start-CandidateWatchdog {
    param($Fixture, [string]$FixtureExe, [IntPtr]$Handle, $Watch,
        [string]$EvidenceDir, [string]$SymbolDir, [string]$ExpectedFrame)
    # Invoke the file inside the runspace. Start-ThreadJob -FilePath parses
    # its contents as a script block and loses the path to sibling scripts.
    Start-ThreadJob -ScriptBlock { param($watchdog) & $watchdog @args } -ArgumentList @(
        (Join-Path $PSScriptRoot 'candidate-watchdog.ps1'), $Fixture, $FixtureExe, $Handle,
        $Watch, $EvidenceDir, $SymbolDir, $ExpectedFrame)
}

function Get-AppWindows {
    if (!$script:UiApp -or $script:UiApp.HasExited) { throw "The Surtitle test process is not running." }
    $condition = [Windows.Automation.PropertyCondition]::new(
        [Windows.Automation.AutomationElement]::ProcessIdProperty, [int]$script:UiApp.Id)
    [Windows.Automation.AutomationElement]::RootElement.FindAll(
        [Windows.Automation.TreeScope]::Children, $condition)
}

function Get-AppWindow {
    Get-AppWindows | Where-Object { $_.Current.Name -eq 'Surtitle' } | Select-Object -First 1
}

function Set-CompactUiWindow($Window) {
    $hwnd = [IntPtr]$Window.Current.NativeWindowHandle
    $scale = [SurtitleUiDesktop]::GetDpiForWindow($hwnd) / 96.0
    $client = [SurtitleUiDesktop+Rect]::new()
    if (!$scale -or ![SurtitleUiDesktop]::GetClientRect($hwnd, [ref]$client)) {
        throw 'Could not measure the Surtitle client area.'
    }
    $outer = $Window.Current.BoundingRectangle
    $transform = $Window.GetCurrentPattern([Windows.Automation.TransformPattern]::Pattern)
    $width = [Math]::Round(840 * $scale)
    $height = [Math]::Round(443 * $scale)
    $transform.Resize($width + $outer.Width - $client.Right, $height + $outer.Height - $client.Bottom)
    $null = Wait-UiState {
        [SurtitleUiDesktop]::GetClientRect($hwnd, [ref]$client) -and
            $client.Right -ge $width -and $client.Right -le $width + 2 -and
            [Math]::Abs($client.Bottom - $height) -le 2
    } 'an 840 by 443 logical pixel client area'
}

function Find-Ui {
    param([string]$Id, [string]$Name, [string]$Type, $Root, [switch]$Enabled, [switch]$LikeName)
    if (!$Id -and !$Name -and !$Type) { throw 'Specify a UI selector.' }
    $conditions = [Collections.Generic.List[Windows.Automation.Condition]]::new()
    $wildId = $Id -and [Management.Automation.WildcardPattern]::ContainsWildcardCharacters($Id)
    if ($Id -and !$wildId) {
        $conditions.Add([Windows.Automation.PropertyCondition]::new(
            [Windows.Automation.AutomationElement]::AutomationIdProperty, $Id))
    }
    if ($Name -and !$LikeName) {
        $conditions.Add([Windows.Automation.PropertyCondition]::new(
            [Windows.Automation.AutomationElement]::NameProperty, $Name))
    }
    if ($Type) {
        $conditions.Add([Windows.Automation.PropertyCondition]::new(
            [Windows.Automation.AutomationElement]::ControlTypeProperty, [Windows.Automation.ControlType]::$Type))
    }
    if ($Enabled) {
        $conditions.Add([Windows.Automation.PropertyCondition]::new(
            [Windows.Automation.AutomationElement]::IsEnabledProperty, $true))
    }
    $condition = switch ($conditions.Count) {
        0 { [Windows.Automation.Condition]::TrueCondition }
        1 { $conditions[0] }
        default { [Windows.Automation.AndCondition]::new($conditions.ToArray()) }
    }
    $roots = if ($Root) { $Root } else { Get-AppWindows }
    foreach ($window in $roots) {
        foreach ($element in $window.FindAll([Windows.Automation.TreeScope]::Subtree, $condition)) {
            if ($wildId -and $element.Current.AutomationId -notlike $Id) { continue }
            if ($LikeName -and $element.Current.Name -notlike $Name) { continue }
            return $element
        }
    }
}

function Wait-UiState {
    param([scriptblock]$Check, [string]$Description, [int]$Seconds = 25)
    $clock = [Diagnostics.Stopwatch]::StartNew()
    do {
        if ($script:UiApp.HasExited) { throw "Surtitle exited ($($script:UiApp.ExitCode)) waiting for $Description" }
        try {
            $private:value = & $Check
            if ($value) { return $value }
        } catch [Windows.Automation.ElementNotAvailableException] {
            # GPUI can replace a control between the query and reading its properties.
        } catch [System.Runtime.InteropServices.COMException] {
            # An owned dialog can disappear while Windows is enumerating it.
        }
        Start-Sleep -Milliseconds 120
    } while ($clock.Elapsed.TotalSeconds -lt $Seconds)
    throw "Timed out ($Seconds seconds) waiting for $Description"
}

function Wait-Ui {
    param([string]$Id, [string]$Name, [string]$Type, $Root, [int]$Seconds = 25, [switch]$Enabled, [switch]$LikeName)
    $query = @{} + $PSBoundParameters
    $query.Remove('Seconds')
    Wait-UiState { Find-Ui @query } "UI id='$Id' name='$Name' type='$Type'" $Seconds
}

function Wait-UiGone {
    param([string]$Id, [string]$Name, [string]$Type, $Root, [int]$Seconds = 25, [switch]$LikeName)
    $query = @{} + $PSBoundParameters
    $query.Remove('Seconds')
    $null = Wait-UiState { !(Find-Ui @query) } "UI to close: id='$Id' name='$Name'" $Seconds
}

function Set-UiForeground {
    param($Window)
    if (!$Window -or $Window.Current.ProcessId -ne $script:UiApp.Id) { throw 'Unexpected input target.' }
    if ([SurtitleUiDesktop]::ForegroundPid() -eq $script:UiApp.Id) { return }
    try { $Window.SetFocus() } catch [System.InvalidOperationException] { }
    $null = [SurtitleUiDesktop]::Activate([IntPtr]$Window.Current.NativeWindowHandle)
    if ([SurtitleUiDesktop]::ForegroundPid() -ne $script:UiApp.Id) {
        $bar = Find-Ui -Type TitleBar -Root $Window
        if ($bar) {
            $bounds = $bar.Current.BoundingRectangle
            if (!$bounds.IsEmpty -and $bounds.Width -gt 200 -and $bounds.Height -gt 0) {
                $point = [Windows.Point]::new($bounds.Left + $bounds.Width * .4, $bounds.Top + $bounds.Height / 2)
                $hit = [Windows.Automation.AutomationElement]::FromPoint($point)
                if ($hit -and $hit.Current.ProcessId -eq $script:UiApp.Id -and
                    [Windows.Automation.Automation]::Compare($hit, $bar) -and
                    [SurtitleUiDesktop]::SetCursorPos([int]$point.X, [int]$point.Y)) {
                    [SurtitleUiDesktop]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
                    [SurtitleUiDesktop]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
                }
            }
        }
    }
    $null = Wait-UiState {
        $null = [SurtitleUiDesktop]::Activate([IntPtr]$Window.Current.NativeWindowHandle)
        [SurtitleUiDesktop]::ForegroundPid() -eq $script:UiApp.Id
    } 'Surtitle to own the foreground' 8
}

function Show-UiTarget {
    param($Element, [string]$ViewportId, [ref]$PopupOwner)
    $walker = [Windows.Automation.TreeWalker]::RawViewWalker
    $window = $Element
    $popup = $false
    $viewport = $null
    while ($window -and $window.Current.ProcessId -eq $script:UiApp.Id) {
        # An in-app dialog also has UIA type Window. Only an HWND can receive the wheel event.
        if ($window.Current.ControlType -eq [Windows.Automation.ControlType]::Window -and
            $window.Current.NativeWindowHandle -ne 0) { break }
        if ($window.Current.ControlType -eq [Windows.Automation.ControlType]::Menu -or
            $window.Current.ControlType -eq [Windows.Automation.ControlType]::Window) { $popup = $true }
        $id = $window.Current.AutomationId
        if (!$ViewportId -and $id -in 'settings-scroll', 'media-scroll') { $ViewportId = $id }
        if ($ViewportId -and $id -eq $ViewportId) {
            $viewport = $window
        }
        $window = $walker.GetParent($window)
    }
    if (!$window -or $window.Current.ProcessId -ne $script:UiApp.Id -or $window.Current.Name -notmatch '^Surtitle(?:$| · )') {
        if ($ViewportId) { throw "Could not locate the window containing '$ViewportId'." }
        return
    }
    if ($ViewportId -and !$viewport) { throw "Target is outside the scroll viewport '$ViewportId'." }
    $scrollRoot = if ($viewport) { $viewport } else { $window }
    $frame = $window.Current.BoundingRectangle
    if (!$viewport) {
        $hwnd = [IntPtr]$window.Current.NativeWindowHandle
        $client = [SurtitleUiDesktop+Rect]::new()
        $origin = [SurtitleUiDesktop+Point]::new()
        if (![SurtitleUiDesktop]::GetClientRect($hwnd, [ref]$client) -or
            ![SurtitleUiDesktop]::ClientToScreen($hwnd, [ref]$origin)) {
            throw "Cannot locate the Surtitle client area."
        }
        $frame = [Windows.Rect]::new($origin.X, $origin.Y, $client.Right, $client.Bottom)
    }
    $name = $Element.Current.Name
    for ($step = 0; $step -le 14; $step++) {
        $bounds = $Element.Current.BoundingRectangle
        if (!$bounds -or $bounds.IsEmpty) {
            if ($viewport) { throw "Control '$name' has no bounds in '$ViewportId'." }
            return
        }
        $center = [Windows.Point]::new($bounds.Left + $bounds.Width / 2, $bounds.Top + $bounds.Height / 2)
        # GPUI Fast exposes the popup through the main UIA tree, but a
        # separate owned HWND handles input. FromPoint sees the window below.
        if ($popup -and !$viewport -and !$Element.Current.IsOffscreen -and
            [SurtitleUiDesktop]::PopupAt($hwnd, [int]$center.X, [int]$center.Y)) {
            if ($PopupOwner) { $PopupOwner.Value = $hwnd }
            return
        }
        if ($viewport) {
            # UIA can hit a clipped child behind a fixed sibling such as the settings footer.
            $frame = $viewport.Current.BoundingRectangle
            if (!$frame -or $frame.IsEmpty) { throw "Scroll viewport '$ViewportId' has no bounds." }
            $inside = $frame.Contains($bounds)
        } else {
            $inside = $frame.Contains($center)
        }
        if ($inside) {
            $hit = [Windows.Automation.AutomationElement]::FromPoint($center)
            # UIA can invoke a background control. Its screen point may be
            # covered by another process even though it is within its panel.
            if ((!$hit -or $hit.Current.ProcessId -ne $script:UiApp.Id) -and !$viewport) { return }
            while ($hit -and $hit.Current.ProcessId -eq $script:UiApp.Id) {
                if ([Windows.Automation.Automation]::Compare($hit, $Element)) { return }
                $hit = $walker.GetParent($hit)
            }
        }
        if ($step -eq 14) { throw "Could not scroll '$name' into its window." }
        # GPUI's Invoke simulates a click at the center of the node, even
        # outside a scroll viewport. Scroll the real panel under the target's
        # X coordinate, in either direction; re-read its bounds after layout.
        $anchor = [Windows.Point]::new(
            [Math]::Clamp($center.X, $frame.Left + 16, $frame.Right - 16),
            $frame.Top + $frame.Height * 0.57)
        $under = [Windows.Automation.AutomationElement]::FromPoint($anchor)
        if (!$under -or $under.Current.ProcessId -ne $script:UiApp.Id) {
            Set-UiForeground $window
            $under = [Windows.Automation.AutomationElement]::FromPoint($anchor)
        }
        while ($under -and ![Windows.Automation.Automation]::Compare($scrollRoot, $under)) {
            $under = $walker.GetParent($under)
        }
        if (!$under) { throw "Cannot scroll '$name': the panel is covered." }
        $delta = if ($center.Y -gt $anchor.Y) { -240 } else { 240 }
        if (![SurtitleUiDesktop]::PostMouseWheel([IntPtr]$window.Current.NativeWindowHandle, $anchor.X, $anchor.Y, $delta)) {
            throw "Cannot send a scroll event to the window containing '$name'."
        }
        Start-Sleep -Milliseconds 150
    }
}

function Click-Ui {
    param([string]$Id, [string]$Name, [string]$Type, $Root, $Element, [int]$Seconds = 25, [switch]$LikeName, [switch]$Physical, [switch]$Enabled, [string]$ViewportId)
    if (!$Element) {
        $query = @{} + $PSBoundParameters
        $query.Remove('Physical')
        $query.Remove('ViewportId')
        $query['Enabled'] = $true
        $Element = Wait-Ui @query
    }
    if ($Element.Current.ProcessId -ne $script:UiApp.Id -or !$Element.Current.IsEnabled) {
        throw 'Target is not an enabled Surtitle control.'
    }
    $pattern = $null
    if ($Element.TryGetCurrentPattern([Windows.Automation.ScrollItemPattern]::Pattern, [ref]$pattern)) {
        $pattern.ScrollIntoView()
    }
    $popupOwner = [IntPtr]::Zero
    Show-UiTarget $Element $ViewportId ([ref]$popupOwner)
    if (!$Physical -and $Element.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) {
        $pattern.Invoke()
        return
    }
    if (!$Physical -and $Element.TryGetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern, [ref]$pattern)) {
        $pattern.Select()
        return
    }
    if (!$Physical -and $Element.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$pattern)) {
        $pattern.Toggle()
        return
    }
    if ($popupOwner -ne [IntPtr]::Zero) {
        $bounds = $Element.Current.BoundingRectangle
        $x = [int]($bounds.Left + $bounds.Width / 2)
        $y = [int]($bounds.Top + $bounds.Height / 2)
        if ([SurtitleUiDesktop]::ForegroundPid() -ne $script:UiApp.Id -or
            ![SurtitleUiDesktop]::PopupAt($popupOwner, $x, $y) -or
            ![SurtitleUiDesktop]::SetCursorPos($x, $y) -or
            ![SurtitleUiDesktop]::PopupAt($popupOwner, $x, $y)) {
            throw 'The fixture popup lost ownership of the click point.'
        }
    } else {
        Move-UiPointer $Element
    }
    [SurtitleUiDesktop]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
    [SurtitleUiDesktop]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
}

function Move-UiPointer($Element) {
    $point = [Windows.Point]::new(0.0, 0.0)
    if (!$Element.TryGetClickablePoint([ref]$point)) {
        # For an AccessKit group, a visible child (e.g. selectable subtitle
        # text) can cover the entire parent. Hit-test the reported bounds and
        # accept the point only when the target owns the hit child.
        $bounds = $Element.Current.BoundingRectangle
        if ($bounds.IsEmpty) { throw "Control has no bounds: $($Element.Current.AutomationId)" }
        $point = [Windows.Point]::new($bounds.Left + $bounds.Width / 2, $bounds.Top + $bounds.Height / 2)
        $hit = [Windows.Automation.AutomationElement]::FromPoint($point)
        $owned = $false
        while ($hit -and $hit.Current.ProcessId -eq $script:UiApp.Id) {
            if ([Windows.Automation.Automation]::Compare($hit, $Element)) { $owned = $true; break }
            $hit = [Windows.Automation.TreeWalker]::RawViewWalker.GetParent($hit)
        }
        if (!$owned) { throw "Control is obscured: $($Element.Current.AutomationId) '$($Element.Current.Name)'" }
    }
    $at = [Windows.Automation.AutomationElement]::FromPoint($point)
    if (!$at -or $at.Current.ProcessId -ne $script:UiApp.Id) { throw 'Clickable point is outside Surtitle.' }
    if (![SurtitleUiDesktop]::SetCursorPos([int]$point.X, [int]$point.Y)) { throw 'Cannot position pointer.' }
}

function Send-UiKeys {
    param([Parameter(Mandatory)][string]$Keys)
    if ([SurtitleUiDesktop]::ForegroundPid() -ne $script:UiApp.Id) {
        throw 'Refusing to send keys outside the Surtitle test process.'
    }
    [System.Windows.Forms.SendKeys]::SendWait($Keys)
}

function Get-FileDialog {
    $condition = [Windows.Automation.PropertyCondition]::new(
        [Windows.Automation.AutomationElement]::ClassNameProperty, '#32770')
    $foreground = [SurtitleUiDesktop]::GetForegroundWindow()
    $candidate = $null
    foreach ($root in Get-AppWindows) {
        foreach ($dialog in $root.FindAll([Windows.Automation.TreeScope]::Subtree, $condition)) {
            $handle = [IntPtr]$dialog.Current.NativeWindowHandle
            if ($dialog.Current.ProcessId -ne $script:UiApp.Id -or ![SurtitleUiDesktop]::IsWindowVisible($handle)) { continue }
            if ($handle -eq $foreground) { return $dialog }
            if (!$candidate -and [SurtitleUiDesktop]::IsWindowEnabled($handle)) { $candidate = $dialog }
        }
    }
    $candidate
}

function Test-UiFileDialogFieldFocus($Edit, [IntPtr]$Handle) {
    if ([SurtitleUiDesktop]::GetForegroundWindow() -ne $Handle) { return $false }
    $focused = [Windows.Automation.AutomationElement]::FocusedElement
    $focused -and [Windows.Automation.Automation]::Compare($focused, $Edit)
}

function Complete-FileDialog {
    param([string[]]$Paths, [switch]$Cancel, [switch]$Save)
    $dialog = Wait-UiState { Get-FileDialog } 'the native Windows file dialog'
    if ($Cancel) {
        Click-Ui -Id 2 -Type Button -Root $dialog
    } else {
        $dialogHandle = [IntPtr]$dialog.Current.NativeWindowHandle
        if (!$Paths -or ($Save -and $Paths.Count -ne 1)) { throw 'Invalid file selection.' }
        foreach ($path in $Paths) {
            if (![IO.Path]::IsPathFullyQualified($path)) { throw "A file dialog needs an absolute path: $path" }
            if (!$Save -and !(Test-Path -LiteralPath $path -PathType Leaf)) { throw "Missing fixture: $path" }
        }
        $edit = Wait-UiState {
            # The Open dialog's Win32 control number is cmb13 (1148).
            # The Save dialog can instead host edit 1001 inside the shell's
            # FileNameControlHost. Never type into the address or search bar.
            foreach ($hostId in 'FileNameControlHost', '1148') {
                $fileHost = Find-Ui -Id $hostId -Root $dialog
                if (!$fileHost) { continue }
                if ($fileHost.Current.ControlType -eq [Windows.Automation.ControlType]::Edit) { return $fileHost }
                $field = Find-Ui -Root $fileHost -Type Edit
                if ($field) { return $field }
            }
            $edits = [Windows.Automation.PropertyCondition]::new(
                [Windows.Automation.AutomationElement]::ControlTypeProperty, [Windows.Automation.ControlType]::Edit)
            foreach ($field in $dialog.FindAll([Windows.Automation.TreeScope]::Descendants, $edits)) {
                if ($field.Current.AutomationId -eq '1001' -and $field.Current.Name -match '^(File name|ファイル名)') {
                    return $field
                }
            }
        } 'the native filename field'
        $text = if ($Paths.Count -eq 1) { $Paths[0] } else { ($Paths | ForEach-Object { '"' + $_ + '"' }) -join ' ' }
        $fileNamePattern = $edit.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern)
        $useKeyboard = $Save.IsPresent
        if ($Save) {
            $null = Wait-UiState {
                if (![SurtitleUiDesktop]::IsWindowVisible($dialogHandle)) {
                    throw 'The Save dialog closed before it supplied a file name.'
                }
                $edit.Current.IsEnabled -and ![string]::IsNullOrWhiteSpace($fileNamePattern.Current.Value)
            } 'the suggested file name in the Save dialog'
            $null = [SurtitleUiDesktop]::Activate($dialogHandle)
        } else {
            try {
                $fileNamePattern.SetValue($text)
            } catch [System.InvalidOperationException], [System.Runtime.InteropServices.COMException] {
                $useKeyboard = $true
            }
        }
        if ($useKeyboard) {
            if (![SurtitleUiDesktop]::IsWindowVisible($dialogHandle)) {
                throw 'The native file dialog closed before its file name could be set.'
            }
            $edit.SetFocus()
            if ($Save) {
                $null = Wait-UiState { Test-UiFileDialogFieldFocus $edit $dialogHandle } 'focus on the Save dialog filename field'
            } elseif (!(Test-UiFileDialogFieldFocus $edit $dialogHandle)) {
                throw 'The native filename field does not have focus.'
            }
            Send-UiKeys '^a'
            if (!(Test-UiFileDialogFieldFocus $edit $dialogHandle)) {
                throw 'The native filename field lost focus before typing.'
            }
            [SurtitleUiDesktop]::TypeUnicode($text)
        }
        $null = Wait-UiState {
            if (![SurtitleUiDesktop]::IsWindowVisible($dialogHandle)) {
                throw 'The native file dialog closed before the selected paths were confirmed.'
            }
            if ($Save -and !(Test-UiFileDialogFieldFocus $edit $dialogHandle)) {
                throw 'The Save dialog lost filename focus during input.'
            }
            $fileNamePattern.Current.Value -ceq $text
        } 'selected paths in the native file name field'
        if ($Save -and $fileNamePattern.Current.Value -cne $text) {
            throw 'The Save dialog changed the file name before confirmation.'
        }
        if (Test-UiFileDialogFieldFocus $edit $dialogHandle) {
            Send-UiKeys '{ENTER}'
        } elseif ($Save) {
            throw 'The Save dialog lost filename focus before confirmation.'
        } else {
            # Depending on the shell version IDOK is a Button or SplitButton.
            # Resolve the actual HWND for this specific dialog and dispatch
            # BM_CLICK to that button if its UIA provider omits InvokePattern.
            $ok = [SurtitleUiDesktop]::GetDlgItem($dialogHandle, 1)
            if ($ok -eq [IntPtr]::Zero) { throw 'The native file dialog has no default action.' }
            $button = [Windows.Automation.AutomationElement]::FromHandle($ok)
            if ($button.Current.ProcessId -ne $script:UiApp.Id -or ![SurtitleUiDesktop]::IsWindowEnabled($ok)) {
                throw 'The native file chooser cannot confirm the supplied filename.'
            }
            $invoke = $null
            if ($button.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern, [ref]$invoke)) {
                $invoke.Invoke()
            } elseif (![SurtitleUiDesktop]::PostMessage($ok, 0x00F5, [UIntPtr]::Zero, [IntPtr]::Zero)) {
                throw 'Windows could not click the native default action.'
            }
        }
    }
    $null = Wait-UiState { !(Get-FileDialog) } 'Windows file dialog to close'
}
