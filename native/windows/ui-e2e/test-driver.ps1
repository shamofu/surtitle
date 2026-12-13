$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'driver.ps1')
$script:UiApp = Get-Process -Id $PID

$value = [pscustomobject]@{ Current = [pscustomobject]@{ Value = 'surtitle.srt' } }
$destination = 'C:\exports\lesson.srt'
$null = Wait-UiState {
    $current = $value.Current.Value
    if ($current -eq 'surtitle.srt') { $value.Current.Value = $destination }
    $current -ceq $destination
} 'the updated file name on a later poll' 2
Write-Output 'Native UI driver polling test passed.'
