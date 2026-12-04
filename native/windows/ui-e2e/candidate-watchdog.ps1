# A separate runspace can sample the fixture even while a UIA provider call
# blocks the scenario. Capture the first sustained hang before the fixture exits.
param($Fixture, [string]$FixtureExe, [IntPtr]$Handle, $Watch, [string]$EvidenceDir, [string]$SymbolDir, [string]$ExpectedFrame)
$ErrorActionPreference = 'Stop'
$ownerId = 0
while (!$Fixture.HasExited) {
    $threadId = [SurtitleUiDesktop]::GetWindowThreadProcessId($Handle, [ref]$ownerId)
    if (!$threadId -or $ownerId -ne $Fixture.Id -or $Fixture.Path -ne $FixtureExe) { return }
    if ($Watch.stop -and !$Watch.probeOnExit) { return }
    $stage = $Watch.stage
    $probeStarted = [datetime]::UtcNow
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
    stage = $stage; firstProbeUtc = $probeStarted.ToString('o')
    firstMissUtc = $firstMissUtc; confirmedUtc = [datetime]::UtcNow.ToString('o')
    processId = $Fixture.Id; mainHwnd = $Handle.ToInt64(); windowThreadId = $threadId; stackStatus = 'starting'
}
$path = Join-Path $EvidenceDir 'candidate-hang.json'
try { $hang.windows = [SurtitleUiDesktop]::SnapshotWindows($Fixture.Id) }
catch { $hang.windowSnapshotError = $_.Exception.Message }
$hang | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $path
$timer = [Diagnostics.Stopwatch]::StartNew()
try {
    . (Join-Path $PSScriptRoot 'candidate-stacks.ps1')
    Save-CandidateThreadStacks -Fixture $Fixture -ThreadId $threadId -SymbolDir $SymbolDir -EvidenceDir $EvidenceDir -ExpectedFrame $ExpectedFrame
    $hang.stackStatus = 'completed'
} catch { $hang.stackStatus = $_.Exception.Message }
$hang.stackCaptureElapsedMs = $timer.ElapsedMilliseconds
$hang | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $path
