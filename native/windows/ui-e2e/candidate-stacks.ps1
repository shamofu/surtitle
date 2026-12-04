# Dot-source this file for Save-CandidateThreadStacks. A separate pwsh runs the
# dump writer so a stuck DbgHelp call cannot stall the watchdog's runspace.
param([int]$DumpFixtureId, [long]$DumpStartTicks, [string]$DumpFixtureExe, [string]$DumpPath)

if ($MyInvocation.InvocationName -ne '.') {
    $ErrorActionPreference = 'Stop'
    if ([IO.Path]::GetFileName($DumpFixtureExe) -ne 'surtitle-ui-test.exe') { throw 'Expected an isolated UI test fixture.' }
    Add-Type @'
using System;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
public static class CandidateMiniDump {
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport("dbghelp.dll", SetLastError = true)]
    public static extern bool MiniDumpWriteDump(SafeProcessHandle process, uint processId,
        SafeFileHandle file, uint dumpType, IntPtr exception, IntPtr userStream, IntPtr callback);
}
'@
    $target = [Diagnostics.Process]::GetProcessById($DumpFixtureId)
    try {
        $handle = $target.SafeHandle
        if ($target.HasExited -or $target.Path -ne $DumpFixtureExe -or
            $target.StartTime.ToUniversalTime().Ticks -ne $DumpStartTicks) { throw 'The fixture process changed.' }
        $file = [IO.File]::Open($DumpPath, [IO.FileMode]::CreateNew)
        try {
            # MiniDumpNormal contains the thread contexts and stack memory.
            if (![CandidateMiniDump]::MiniDumpWriteDump($handle, $DumpFixtureId, $file.SafeFileHandle, 0,
                    [IntPtr]::Zero, [IntPtr]::Zero, [IntPtr]::Zero)) {
                throw [ComponentModel.Win32Exception]::new([Runtime.InteropServices.Marshal]::GetLastWin32Error())
            }
        } finally { $file.Dispose() }
    } finally { $target.Dispose() }
    return
}

function Invoke-CandidateStackTool([string]$Exe, [string[]]$ToolArguments, [int]$TimeoutMs, [string]$Log) {
    $info = [Diagnostics.ProcessStartInfo]::new($Exe)
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    foreach ($arg in $ToolArguments) { $info.ArgumentList.Add($arg) }
    $process = [Diagnostics.Process]::Start($info)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        $timedOut = !$process.WaitForExit($TimeoutMs)
        if ($timedOut) {
            $process.Kill($true)
            $null = $process.WaitForExit(2000)
        }
        if (![Threading.Tasks.Task]::WaitAll([Threading.Tasks.Task[]]@($stdout, $stderr), 1000)) {
            throw "Output from $Exe did not close."
        }
        $out = $stdout.GetAwaiter().GetResult()
        $err = $stderr.GetAwaiter().GetResult()
        @("[$([IO.Path]::GetFileName($Exe)) stdout]", $out, '[stderr]', $err) | Add-Content -LiteralPath $Log
        if ($timedOut) { throw "$Exe exceeded its ${TimeoutMs}ms deadline." }
        if ($process.ExitCode -ne 0) { throw "$Exe exited with code $($process.ExitCode)." }
        return $out
    } finally { $process.Dispose() }
}

function Save-CandidateThreadStacks {
    param(
        [Parameter(Mandatory)][Diagnostics.Process]$Fixture,
        [Parameter(Mandatory)][uint32]$ThreadId,
        [Parameter(Mandatory)][string]$SymbolDir,
        [Parameter(Mandatory)][string]$EvidenceDir,
        [string]$ExpectedFrame
    )
    $log = Join-Path $EvidenceDir 'candidate-thread-stacks.txt'
    $dump = Join-Path ([IO.Path]::GetTempPath()) ("surtitle-candidate-" + [guid]::NewGuid().ToString('N') + '.dmp')
    try {
        $fixtureExe = $Fixture.Path
        if ($Fixture.HasExited -or [IO.Path]::GetFileName($fixtureExe) -ne 'surtitle-ui-test.exe') {
            throw 'Expected a running isolated UI test fixture.'
        }
        $symbolPath = (Resolve-Path -LiteralPath $SymbolDir -ErrorAction Stop).Path
        $kits = Get-ItemPropertyValue 'HKLM:\SOFTWARE\Microsoft\Windows Kits\Installed Roots' KitsRoot10 -ErrorAction SilentlyContinue
        $debuggerPath = if ($kits) { Join-Path $kits 'Debuggers/x64/cdb.exe' }
        if (!$debuggerPath -or !(Test-Path -LiteralPath $debuggerPath -PathType Leaf)) {
            $debuggerPath = (Get-Command cdb.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1).Source
        }
        if (!$debuggerPath) { throw 'The Windows SDK x64 debugger is unavailable.' }

        $null = Invoke-CandidateStackTool (Join-Path $PSHOME 'pwsh.exe') @(
            '-NoProfile', '-NonInteractive', '-File', $PSCommandPath, $Fixture.Id,
            $Fixture.StartTime.ToUniversalTime().Ticks, $fixtureExe, $dump
        ) 10000 $log

        # kn omits locals and argument values. Use only this build's symbols
        # and the still-present fixture image to unwind the offline dump.
        $imagePath = [IO.Path]::GetDirectoryName($fixtureExe) + ';' + $symbolPath
        $trace = Invoke-CandidateStackTool $debuggerPath @(
            '-sins', '-ses', '-y', $symbolPath, '-i', $imagePath,
            '-c', '.echo SURTITLE_STACKS_BEGIN;~* kn;.echo SURTITLE_STACKS_END;lmv m surtitle_ui_test;q', '-z', $dump
        ) 15000 $log
        # A successful kn can contain only raw module offsets. -ses rejects
        # mismatches; verify the renamed fixture actually loaded its PDB.
        $symbols = [regex]::Match($trace, '(?im)^[0-9a-f`]+[ \t]+[0-9a-f`]+[ \t]+surtitle_ui_test\b[^\r\n(]*\([^\r\n)]*pdb symbols[^\r\n)]*\)[ \t]+[^\r\n]+\.pdb[ \t]*\r?$')
        if (!$symbols.Success) { throw 'CDB did not load matching PDB symbols for the UI test fixture.' }
        $section = [regex]::Match($trace, '(?ms)^SURTITLE_STACKS_BEGIN[ \t]*\r?\n(?<stacks>.*?)^SURTITLE_STACKS_END[ \t]*\r?$')
        $stacks = $section.Groups['stacks'].Value
        $inTarget = $false
        foreach ($line in $stacks -split '\r?\n') {
            if ($line -match '^[ .#*\t]*\d+\s+Id:\s+([0-9a-f]+)\.([0-9a-f]+)\b') {
                $inTarget = [Convert]::ToUInt32($Matches[1], 16) -eq $Fixture.Id -and
                    [Convert]::ToUInt32($Matches[2], 16) -eq $ThreadId
            } elseif ($inTarget -and $line -match '^\s*[0-9a-f]+\s+[0-9a-f`]{16,17}\s+[0-9a-f`]{16,17}\s+\S' -and
                (!$ExpectedFrame -or $line.Contains($ExpectedFrame))) {
                @($symbols.Value.Trim(), '', $stacks) | Set-Content -LiteralPath $log
                return
            }
        }
        throw "CDB did not report a stack frame for fixture thread $ThreadId (expected frame '$ExpectedFrame')."
    } catch {
        "Stack capture failed: $($_.Exception.Message)" | Add-Content -LiteralPath $log
        throw
    } finally {
        if ([IO.File]::Exists($dump)) { [IO.File]::Delete($dump) }
    }
}
