param([int]$AppId, [int]$X, [int]$Y, [Parameter(ValueFromRemainingArguments)][string[]]$Files)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
if ([Windows.Forms.Application]::OleRequired() -ne [Threading.ApartmentState]::STA) {
    throw 'The Windows file-drop source requires an initialized STA.'
}

# OLE owns the calling thread during DoDragDrop. Feed mouse motion and release
# from a worker so a filtered WM_TIMER in the modal loop cannot stall the drag.
Add-Type @'
using System;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Threading;
using System.Threading.Tasks;
public static class FileDragMouse {
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, int dx, int dy, int data, UIntPtr extra);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(long point);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out int pid);
    public static int ProcessAt(int x, int y) {
        int pid;
        GetWindowThreadProcessId(WindowFromPoint(((long)y << 32) | (uint)x), out pid);
        return pid;
    }
    public static Task DragTo(int x, int y, int target, ManualResetEventSlim accepted) {
        return Task.Run(() => {
            try {
                Thread.Sleep(150);
                var timer = Stopwatch.StartNew();
                int offset = 0;
                while (timer.Elapsed.TotalSeconds < 5 && ProcessAt(x, y) == target) {
                    SetCursorPos(x + offset, y);
                    if (accepted.Wait(75)) break;
                    offset = 1 - offset;
                }
            } finally {
                mouse_event(4, 0, 0, 0, UIntPtr.Zero);
            }
        });
    }
}
'@
$null = [FileDragMouse]::SetThreadDpiAwarenessContext([IntPtr](-4))
$data = [Windows.Forms.DataObject]::new()
$list = [Collections.Specialized.StringCollection]::new()
$list.AddRange($Files)
$data.SetFileDropList($list)
$source = [Windows.Forms.Form]::new()
$accepted = [Threading.ManualResetEventSlim]::new()
try {
    $source.FormBorderStyle = 'None'
    $source.StartPosition = 'Manual'
    $source.ShowInTaskbar = $false
    $source.TopMost = $true
    $source.Location = [Drawing.Point]::new(($X - 220), $Y)
    $source.Size = [Drawing.Size]::new(24, 24)
    $source.Show()
    [Windows.Forms.Application]::DoEvents()
    $origin = $source.PointToScreen([Drawing.Point]::new(8, 8))
    $startOwner = [FileDragMouse]::ProcessAt($origin.X, $origin.Y)
    $endOwner = [FileDragMouse]::ProcessAt($X, $Y)
    if ($startOwner -ne $PID -or $endOwner -ne $AppId) {
        throw "Drag source $origin belongs to $startOwner (expected $PID), target ($X,$Y) belongs to $endOwner (expected $AppId)."
    }
    $drag = @{ Effect = 'None'; Feedback = 0; Queries = 0; LastKey = 0 }
    $source.add_GiveFeedback({
        param($sender, $eventArgs)
        $drag.Feedback++
        if ($eventArgs.Effect -eq [Windows.Forms.DragDropEffects]::Copy) { $accepted.Set() }
    })
    $source.add_QueryContinueDrag({
        param($sender, $eventArgs)
        $drag.Queries++
        $drag.LastKey = $eventArgs.KeyState
    })
    $source.add_MouseDown({
        $motion = [FileDragMouse]::DragTo($X, $Y, $AppId, $accepted)
        $drag.Effect = $source.DoDragDrop($data, [Windows.Forms.DragDropEffects]::Copy)
        $motion.GetAwaiter().GetResult()
        $source.Close()
    })
    $null = [FileDragMouse]::SetCursorPos($origin.X, $origin.Y)
    [FileDragMouse]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
    [Windows.Forms.Application]::Run($source)
    if ($drag.Effect -ne [Windows.Forms.DragDropEffects]::Copy) {
        throw "OLE file drop returned $($drag.Effect) (feedback $($drag.Feedback), accepted $($accepted.IsSet), queries $($drag.Queries), keys $($drag.LastKey))."
    }
} finally {
    $source.Dispose()
    $accepted.Dispose()
}
