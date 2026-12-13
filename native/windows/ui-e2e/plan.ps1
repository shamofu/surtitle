function Get-UiCaptionWidths([int]$AvailablePixels, [int]$Dpi) {
    $scale = $Dpi / 96.0
    if ($AvailablePixels -ge [Math]::Round(1120 * $scale)) { return 840, 1120 }
    if ($AvailablePixels -ge [Math]::Round(1000 * $scale)) { return 840, 1000 }
    throw "The caption fixture needs at least 1000 px of logical width. Available: $AvailablePixels physical px at $Dpi DPI."
}

function Get-UiE2ePlan {
    param(
        [Parameter(Mandatory)][AllowEmptyCollection()][string[]]$Scenario,
        [string]$ScenarioDirectory = (Join-Path $PSScriptRoot 'scenarios')
    )
    $files = @(Get-ChildItem -LiteralPath $ScenarioDirectory -Filter '*.ps1' -File | Sort-Object Name)
    $knownNames = @('*', 'core', 'multi', 'faults', 'compositor', 'caption') + @($files.BaseName)
    $requested = @($Scenario | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() })
    foreach ($name in $requested) {
        if ($name -notin $knownNames) {
            throw "Unknown native scenario '$name'. Choose from: $($knownNames -join ', ')."
        }
    }

    $full = '*' -in $requested
    $learning = $full -or '10-learning' -in $requested -or '30-transfer' -in $requested -or '50-management' -in $requested
    if ($full -and !$files.Count) { throw 'No native scenarios were discovered.' }
    if ($learning -and '10-learning' -notin $files.BaseName) {
        throw 'The reviewed card fixture requires the 10-learning scenario.'
    }
    $transcribeAndCapture = $learning -or 'core' -in $requested
    $textAi = $full -or '15-text-ai' -in $requested
    $media = $full -or '20-media' -in $requested
    $hasRegisteredMedia = $transcribeAndCapture -or $textAi -or $media

    function New-UiE2eStep([string]$Name, [string]$Profile, [string]$Script = '') {
        [pscustomobject]@{
            Name = $Name
            Profile = $Profile
            Script = $Script
            UsesVideo = $Profile -notin 'caption', 'settings'
        }
    }

    if ($transcribeAndCapture) {
        New-UiE2eStep 'select-register-transcribe-and-save' 'learning'
    } elseif ($textAi) {
        # Text AI checks all three result types and counts the initial transcription send.
        New-UiE2eStep 'prepare-transcript' 'learning'
    } elseif ($media) {
        New-UiE2eStep 'prepare-registered-media' 'learning'
    }

    foreach ($file in $files) {
        $name = $file.BaseName
        if (!$full -and $name -notin $requested -and !($name -eq '10-learning' -and $learning)) { continue }
        switch ($name) {
            '20-media' {
                if (!$transcribeAndCapture -and !$textAi) {
                    # The first extraction must archive an edition already attached to the work.
                    New-UiE2eStep 'prepare-initial-subtitles' 'learning'
                }
            }
            '30-transfer' {
                if (!$media) {
                    # Exports check the reviewed card from 10-learning and the current SRT text.
                    New-UiE2eStep 'prepare-export-subtitles' 'learning'
                }
            }
            '50-management' {
                if (!$media) {
                    # Removal checks the reviewed card and that the relinked source survives.
                    New-UiE2eStep 'prepare-relinked-media' 'learning'
                }
            }
        }
        $profile = if ($name -eq '40-settings' -and !$hasRegisteredMedia) { 'settings' } else { 'learning' }
        New-UiE2eStep $name $profile $file.FullName
    }

    if ($full -or 'core' -in $requested -or 'multi' -in $requested) {
        New-UiE2eStep 'multi-file-registration-and-persistence' 'multi-import'
    }
    if ($full -or 'faults' -in $requested) {
        New-UiE2eStep 'ai-fault-recovery' 'fault'
    }
    if ($full -or 'compositor' -in $requested) {
        New-UiE2eStep 'compositor-dynamic-texture' 'dynamic-texture'
        New-UiE2eStep 'compositor-child-video' 'child-video'
    }
    if ($full -or 'caption' -in $requested) {
        New-UiE2eStep 'caption' 'caption'
    }
}
