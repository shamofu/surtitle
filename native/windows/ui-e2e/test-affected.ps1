$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'affected.ps1')

function Assert-Affected([string[]]$Paths, [string[]]$Expected) {
    $actual = @(Select-UiAffectedScenario $Paths)
    if (($actual -join ',') -cne (($Expected | Sort-Object -Unique) -join ',')) {
        throw "For [$($Paths -join ', ')] expected [$Expected], got [$actual]."
    }
}

Assert-Affected @() @()
Assert-Affected @('docs/testing.md', 'crates/desktop/src/ui/tests/keyboard.rs') @()
Assert-Affected @('crates/desktop/src/ui/caption.rs') @('20-media', 'caption')
Assert-Affected @('native/windows/ui-e2e/caption.ps1') @('20-media', 'caption')
Assert-Affected @('crates/desktop/src/ui/caption.rs', 'native/windows/ui-e2e/caption.ps1') @('20-media', 'caption')
Assert-Affected @('crates/desktop/src/ui/caption.rs', 'crates/desktop/src/ui/settings/forms.rs') @('20-media', 'caption', '40-settings')
Assert-Affected @('crates/desktop/src/ui/settings/render.rs') @('40-settings', '30-transfer')
Assert-Affected @('crates/desktop/src/ui/media.rs') @('20-media', '50-management', 'compositor')
Assert-Affected @('crates/desktop/src/player/video.rs', 'crates/desktop/src/player/native/render.rs') @('20-media', 'compositor')
Assert-Affected @('crates/desktop/tests/native_host_pixels.rs', 'crates/desktop/tests/support/desktop_crop.rs') @('20-media', 'compositor')
Assert-Affected @('native/windows/ui-e2e/scenarios/50-management.ps1') @('50-management')
Assert-Affected @('crates/desktop/src/ui/caption.rs', 'crates/desktop/src/ui/mod.rs') @('*')
Assert-Affected @('Cargo.lock', 'crates/desktop/src/ui/style.rs') @('*')
Assert-Affected @('docs/new-code.rs') @('*')
