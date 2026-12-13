# Map only well-scoped changes. Shared or unrecognized code uses the full suite.
function Get-UiScenarioForPath([string]$Path) {
    switch -Regex ($Path) {
        '^(docs/.*\.md|README\.md|AGENTS\.md|crates/desktop/src/ui/tests(/.*\.rs|\.rs))$' { return }
        '^(crates/desktop/src/ui/caption\.rs|native/windows/ui-e2e/caption\.ps1)$' { return '20-media', 'caption' }
        '^crates/desktop/src/ui/settings/(forms|tools|models)\.rs$' { return '40-settings' }
        '^crates/desktop/src/ui/settings(/.*)?\.rs$' { return '40-settings', '30-transfer' }
        '^crates/desktop/src/ui/media\.rs$' { return '20-media', '50-management', 'compositor' }
        '^crates/desktop/src/ui/source_form\.rs$' { return '20-media', '50-management' }
        '^crates/desktop/src/ui/(transfer|recovery)(/.*)?\.rs$' { return '30-transfer' }
        '^crates/desktop/src/ui/cards/.*\.rs$' { return '10-learning', '30-transfer', '50-management' }
        '^crates/desktop/src/ui/(ai(/.*)?|activity_window)\.rs$' { return '10-learning', '15-text-ai', 'faults' }
        '^crates/desktop/src/ui/(study(/.*)?|captions)\.rs$' { return '10-learning', '15-text-ai', '20-media', 'faults', 'compositor' }
        '^crates/desktop/src/ui/(library|import(/.*)?)\.rs$' { return '10-learning', 'multi', '50-drop-and-retry', '50-management', '30-transfer' }
        '^crates/desktop/(src/player/(video|native/render)|tests/native_host_pixels|tests/support/desktop_crop|examples/candidate_capture(/windows)?)\.rs$' { return 'compositor', '20-media' }
        '^native/windows/ui-e2e/scenarios/([^/]+)\.ps1$' { return $Matches[1] }
        '^native/windows/ui-e2e/fault-recovery\.ps1$' { return 'faults' }
        '^native/windows/ui-e2e/compositor\.ps1$' { return 'compositor' }
        '^native/windows/ui-e2e/file-drop-source\.ps1$' { return '50-drop-and-retry' }
        default { return '*' }
    }
}

function Select-UiAffectedScenario([string[]]$Paths) {
    $selected = foreach ($path in $Paths) {
        if (!$path) { continue }
        $matchesForPath = @(Get-UiScenarioForPath $path)
        Write-Verbose "$path -> $($matchesForPath -join ', ')"
        $matchesForPath
    }
    if ('*' -in $selected) { return '*' }
    $selected | Sort-Object -Unique
}

function Get-UiAffectedScenario([string]$Repo, [string]$BaseRef = 'HEAD') {
    $base = & git -C $Repo merge-base -- $BaseRef HEAD
    if ($LASTEXITCODE -ne 0 -or !$base) { throw "Could not find a common ancestor of '$BaseRef' and HEAD." }
    # The working-tree diff includes staged and unstaged changes. Disabling rename
    # detection also checks the old path when a file moves between two areas.
    $tracked = & git -C $Repo -c core.quotepath=false diff --name-only --no-renames $base --
    if ($LASTEXITCODE -ne 0) { throw 'Could not read the tracked changes for Windows E2E.' }
    $untracked = & git -C $Repo -c core.quotepath=false ls-files --others --exclude-standard
    if ($LASTEXITCODE -ne 0) { throw 'Could not read the untracked changes for Windows E2E.' }
    Select-UiAffectedScenario (@($tracked) + @($untracked))
}
