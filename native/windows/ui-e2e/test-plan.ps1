$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'plan.ps1')
$scenarioDirectory = Join-Path $PSScriptRoot 'scenarios'
$runner = Join-Path $PSScriptRoot '../ui-e2e.ps1'
$transcribe = 'select-register-transcribe-and-save'
$multi = 'multi-file-registration-and-persistence'
$fault = 'ai-fault-recovery'
$compositor = @('compositor-dynamic-texture', 'compositor-child-video')

function Assert-Sequence([string]$Case, [string[]]$Actual, [string[]]$Expected) {
    if (($Actual -join '|') -cne ($Expected -join '|')) {
        throw "$Case expected [$($Expected -join ', ')], got [$($Actual -join ', ')]."
    }
}

function Assert-Plan([string[]]$Selection, [string[]]$Expected) {
    $steps = @(Get-UiE2ePlan -Scenario $Selection -ScenarioDirectory $scenarioDirectory)
    Assert-Sequence "Plan for [$($Selection -join ', ')]" $steps.Name $Expected
}

$allLeaves = @(Get-ChildItem -LiteralPath $scenarioDirectory -Filter '*.ps1' -File | Sort-Object Name)
Assert-Plan @('*') (@($transcribe) + @($allLeaves.BaseName) + @($multi, $fault) + $compositor + 'caption')
Assert-Plan @('core') @($transcribe, $multi)
Assert-Plan @('multi') @($multi)
Assert-Plan @('faults') @($fault)
Assert-Plan @('compositor') $compositor
Assert-Plan @('caption') @('caption')
Assert-Plan @('10-learning') @($transcribe, '10-learning')
Assert-Plan @('15-text-ai') @('prepare-transcript', '15-text-ai')
Assert-Plan @('20-media') @('prepare-registered-media', 'prepare-initial-subtitles', '20-media')
Assert-Plan @('30-transfer') @($transcribe, '10-learning', 'prepare-export-subtitles', '30-transfer')
Assert-Plan @('40-settings') @('40-settings')
Assert-Plan @('40-settings,faults') @('40-settings', $fault)
Assert-Plan @('50-drop-and-retry') @('50-drop-and-retry')
Assert-Plan @('50-management') @($transcribe, '10-learning', 'prepare-relinked-media', '50-management')
Assert-Plan @('caption,30-transfer,20-media', '30-transfer', '50-management') @(
    $transcribe, '10-learning', '20-media', '30-transfer', '50-management', 'caption'
)
Assert-Plan @() @()

$caption = Get-UiE2ePlan -Scenario @('caption') -ScenarioDirectory $scenarioDirectory
if ($caption.Profile -ne 'caption' -or $caption.UsesVideo) {
    throw 'Caption must have its own fixture profile without a video.'
}
Assert-Sequence 'Runner caption widths' (Get-UiCaptionWidths 1022 96) @(840, 1000)
Assert-Sequence 'Wide caption at 150% DPI' (Get-UiCaptionWidths 1680 144) @(840, 1120)
Assert-Sequence 'Narrow caption at 150% DPI' (Get-UiCaptionWidths 1679 144) @(840, 1000)
try {
    Get-UiCaptionWidths 999 96
    throw 'The wide caption check was skipped.'
} catch {
    if ($_.Exception.Message -notlike '*1000 px*') { throw }
}
$settings = Get-UiE2ePlan -Scenario @('40-settings') -ScenarioDirectory $scenarioDirectory
if ($settings.Profile -ne 'settings' -or $settings.UsesVideo) {
    throw 'Standalone Settings must have its own fixture profile without a video.'
}
$sharedSettings = Get-UiE2ePlan -Scenario @('20-media,40-settings') -ScenarioDirectory $scenarioDirectory |
    Where-Object Name -eq '40-settings'
if ($sharedSettings.Profile -ne 'learning') { throw 'Combined Settings must reuse the registered media.' }

$listed = @(& $runner -Scenario ' 40-settings,caption ' -ListOnly -ResourceDir (Join-Path $PSScriptRoot 'no-resources'))
Assert-Sequence 'Headless runner list' $listed @('40-settings', 'caption')
$ime = @(& $runner -Scenario 50-management -JapaneseIme -ListOnly)
if ('50-management' -notin $ime) { throw 'The IME plan must include the card editor.' }
foreach ($selection in @(@(), @('caption'))) {
    try {
        $null = & $runner -Scenario $selection -JapaneseIme -ListOnly
        throw "The runner accepted an IME check that would never run for [$selection]."
    } catch {
        if ($_.Exception.Message -notlike '*-Scenario 50-management -JapaneseIme*') { throw }
    }
}
try {
    & $runner -Scenario caption -Affected -ListOnly
    throw 'The runner accepted mutually exclusive arguments.'
} catch {
    if ($_.Exception.Message -notlike '*mutually exclusive*' -or
        $_.Exception.Message -eq 'The runner accepted mutually exclusive arguments.') { throw }
}
try {
    & $runner -Scenario does-not-exist -ListOnly
    throw 'The runner accepted an unknown scenario.'
} catch {
    if ($_.Exception.Message -notlike "Unknown native scenario 'does-not-exist'.*") { throw }
}
Write-Output 'Native UI scenario planner tests passed.'
& (Join-Path $PSScriptRoot 'test-affected.ps1')
if ($IsWindows) { & (Join-Path $PSScriptRoot 'test-driver.ps1') }
