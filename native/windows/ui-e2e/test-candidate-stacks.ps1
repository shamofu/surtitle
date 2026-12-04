$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
. (Join-Path $PSScriptRoot 'driver.ps1')

$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$runId = [Guid]::NewGuid().ToString('N')
$build = Join-Path $repo "work/target/stack-preflight/$runId"
$fixtureDir = Join-Path $build 'fixture'
$evidence = Join-Path $repo "work/test-results/stack-preflight/$runId"
$null = New-Item -ItemType Directory -Path $fixtureDir, $evidence
$program = Join-Path $build 'candidate_stack_probe.exe'
$fixtureExe = Join-Path $fixtureDir 'surtitle-ui-test.exe'
& rustc --edition 2024 -C debuginfo=1 --out-dir $build (Join-Path $PSScriptRoot 'candidate_stack_probe.rs')
# The real UI driver copies surtitle.exe under this alias before launching it.
Copy-Item -LiteralPath $program -Destination $fixtureExe

$info = [Diagnostics.ProcessStartInfo]::new($fixtureExe)
$info.UseShellExecute = $false
$info.CreateNoWindow = $true
$info.RedirectStandardInput = $true
$info.RedirectStandardOutput = $true
$fixture = [Diagnostics.Process]::Start($info)
$watch = [hashtable]::Synchronized(@{ stage = 'preflight'; stop = $false; probeOnExit = $false })
$job = $null
try {
    $ready = $fixture.StandardOutput.ReadLineAsync()
    if (!$ready.Wait(10000)) { throw 'Stack preflight timed out waiting for its window handles.' }
    $ids = $ready.GetAwaiter().GetResult() -split ' '
    if ($ids.Count -ne 3) { throw 'The probe did not identify its thread and both test windows.' }
    $threadId = [uint32]::Parse($ids[0])
    $handle = [IntPtr]::new([long]::Parse($ids[1]))
    $popup = [long]::Parse($ids[2])
    if ($fixture.HasExited -or $fixture.Path -ne $fixtureExe -or $threadId -notin $fixture.Threads.Id) {
        throw 'Stack preflight could not confirm its fixture and waiting thread.'
    }
    $job = Start-CandidateWatchdog -Fixture $fixture -FixtureExe $fixtureExe -Handle $handle -Watch $watch `
        -EvidenceDir $evidence -SymbolDir $build -ExpectedFrame 'wait_for_candidate_stack_preflight'
    if (!(Wait-Job $job -Timeout 45)) { throw 'Stack preflight timed out waiting for the watchdog.' }
    Receive-Job $job -ErrorAction Stop
    $hang = Get-Content -Raw -LiteralPath (Join-Path $evidence 'candidate-hang.json') | ConvertFrom-Json
    if ($hang.stackStatus -ne 'completed' -or $hang.processId -ne $fixture.Id -or $hang.windowThreadId -ne $threadId) {
        throw "The watchdog failed to verify the expected thread and wait frame: $($hang.stackStatus)"
    }
    $windows = $hang.windows.fixtureWindows
    if ($hang.mainHwnd -ne $handle.ToInt64() -or $handle.ToInt64() -notin $windows.hwnd -or
        !($windows | Where-Object { $_.hwnd -eq $popup -and $_.ownerHwnd -eq $handle.ToInt64() })) {
        throw 'The watchdog did not capture the main window and its owned popup.'
    }
} finally {
    $watch.stop = $true
    try {
        if (!$fixture.HasExited) {
            $fixture.StandardInput.WriteLine()
            $fixture.StandardInput.Close()
        }
    } finally {
        if (!$fixture.WaitForExit(2000)) {
            $fixture.Kill()
            $null = $fixture.WaitForExit(2000)
        }
        $fixture.Dispose()
        if ($job) { Remove-Job -Job $job -Force }
    }
}
