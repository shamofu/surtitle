# A separate runspace can sample the fixture even while a UIA provider call
# blocks the scenario. Confirm two consecutive missed replies before CDB
# briefly suspends the fixture for a consistent stack snapshot.
param($Fixture, [string]$FixtureExe, [IntPtr]$Handle, $Watch, [string]$EvidenceDir, [string]$SymbolDir)
$ErrorActionPreference = 'Stop'
$ownerId = 0
while (!$Fixture.HasExited) {
    $threadId = [SurtitleUiDesktop]::GetWindowThreadProcessId($Handle, [ref]$ownerId)
    if (!$threadId -or $ownerId -ne $Fixture.Id -or $Fixture.Path -ne $FixtureExe) { return }
    if ($Watch.stop -and !$Watch.probeOnExit) { return }
    $stage = $Watch.stage
    if (![SurtitleUiDesktop]::RespondsToMessages($Handle)) {
        $firstMissUtc = [datetime]::UtcNow.ToString('o')
        Start-Sleep -Milliseconds 250
        if ([SurtitleUiDesktop]::GetWindowThreadProcessId($Handle, [ref]$ownerId) -ne $threadId -or
            $ownerId -ne $Fixture.Id -or $Fixture.HasExited) { return }
        if (![SurtitleUiDesktop]::RespondsToMessages($Handle)) { break }
    }
    if ($Watch.stop) { return }
    Start-Sleep -Milliseconds 250
}
if ($Fixture.HasExited) { return }
$hang = [ordered]@{
    stage = $stage; firstMissUtc = $firstMissUtc; confirmedUtc = [datetime]::UtcNow.ToString('o')
    processId = $Fixture.Id; windowThreadId = $threadId; stackStatus = 'starting'
}
$path = Join-Path $EvidenceDir 'candidate-hang.json'
$hang | ConvertTo-Json | Set-Content -LiteralPath $path
try {
    # The hosted x64 Windows SDK installs CDB outside PATH. Resolve it only
    # when needed and keep symbol loading local and bounded.
    $kits = (Get-ItemPropertyValue 'HKLM:\SOFTWARE\Microsoft\Windows Kits\Installed Roots' KitsRoot10)
    $debuggerPath = Join-Path $kits 'Debuggers/x64/cdb.exe'
    if (!(Test-Path -LiteralPath $debuggerPath -PathType Leaf)) { throw 'The Windows SDK x64 debugger is unavailable.' }
    $info = [Diagnostics.ProcessStartInfo]::new($debuggerPath)
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $log = Join-Path $EvidenceDir 'candidate-thread-stacks.txt'
    foreach ($arg in @('-pv', '-pd', '-p', $Fixture.Id, '-sins', '-y', $SymbolDir, '-logo', $log, '-c', '~* kn;qd')) {
        $info.ArgumentList.Add([string]$arg)
    }
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $debuggerProcess = [Diagnostics.Process]::Start($info)
    try {
        if (!$debuggerProcess.WaitForExit(15000)) {
            $debuggerProcess.Kill()
            $null = $debuggerProcess.WaitForExit(1000)
            throw 'CDB exceeded 15 seconds.'
        }
        $windowThread = ('(?i)\bId:\s+0*{0:x}\.0*{1:x}\b' -f $Fixture.Id, $threadId)
        if ($debuggerProcess.ExitCode -ne 0 -or !(Select-String -LiteralPath $log -Quiet -Pattern $windowThread) -or
            !(Select-String -LiteralPath $log -Quiet -Pattern 'Call Site')) {
            throw "CDB did not report the fixture window thread and stacks (exit $($debuggerProcess.ExitCode))."
        }
        $hang.stackStatus = 'completed'
    } finally {
        $hang.debuggerElapsedMs = $timer.ElapsedMilliseconds
        $debuggerProcess.Dispose()
    }
} catch { $hang.stackStatus = $_.Exception.Message }
$hang | ConvertTo-Json | Set-Content -LiteralPath $path
