# The opt-in hardware run uses an installed Japanese IME in the fixture dialog.
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class SurtitleUiIme {
    [DllImport("user32.dll")] public static extern IntPtr GetKeyboardLayout(uint thread);
    [DllImport("imm32.dll")] public static extern IntPtr ImmGetDefaultIMEWnd(IntPtr window);
    [DllImport("user32.dll", SetLastError=true)]
    static extern IntPtr SendMessageTimeoutW(IntPtr window, uint message, IntPtr w, IntPtr l,
        uint flags, uint timeout, out IntPtr result);
    public static IntPtr Send(IntPtr window, uint message, int w, IntPtr l) {
        IntPtr result;
        if (SendMessageTimeoutW(window, message, (IntPtr)w, l, 2, 2000, out result) == IntPtr.Zero)
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        return result;
    }
}
'@
$field = Wait-Ui -Id card-meaning -Enabled
Click-Ui -Element $field
$dialog = [SurtitleUiDesktop]::GetForegroundWindow()
if ([SurtitleUiDesktop]::ForegroundPid() -ne $script:UiApp.Id) { throw 'Expected the fixture dialog to own keyboard focus.' }
$processId = 0
$thread = [SurtitleUiDesktop]::GetWindowThreadProcessId($dialog, [ref]$processId)
$original = [SurtitleUiIme]::GetKeyboardLayout($thread)
$japanese = [Windows.Forms.InputLanguage]::InstalledInputLanguages |
    Where-Object { $_.Culture.TwoLetterISOLanguageName -eq 'ja' } | Select-Object -First 1
if (!$japanese) { throw 'Japanese IME is unavailable for this run.' }
$ime = [IntPtr]::Zero
$open = $null
try {
    $null = [SurtitleUiIme]::Send($dialog, 0x50, 0, $japanese.Handle)
    $null = Wait-UiState { ([SurtitleUiIme]::GetKeyboardLayout($thread).ToInt64() -band 0xffff) -eq 0x0411 } 'a Japanese input language on the fixture'
    $ime = [SurtitleUiIme]::ImmGetDefaultIMEWnd($dialog)
    if ($ime -eq [IntPtr]::Zero) { throw 'The fixture window has no Japanese input context.' }
    $open = [SurtitleUiIme]::Send($ime, 0x0283, 5, [IntPtr]::Zero)
    $null = [SurtitleUiIme]::Send($ime, 0x0283, 6, [IntPtr]1)
    Send-UiKeys '^{END}'
    $pattern = $field.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern)
    $before = $pattern.Current.Value
    Send-UiKeys 'ka'
    $null = Wait-UiState { $pattern.Current.Value -eq ($before + 'か') } 'a real Japanese preedit in the focused field' 8
    Send-UiKeys '{ESC}'
    $null = Wait-UiState {
        (Find-Ui -Id card-meaning) -and $pattern.Current.Value -eq $before
    } 'Escape to cancel composition and keep the card dialog open'
} finally {
    if ($null -ne $open) { $null = [SurtitleUiIme]::Send($ime, 0x0283, 6, $open) }
    $null = [SurtitleUiIme]::Send($dialog, 0x50, 0, $original)
}
