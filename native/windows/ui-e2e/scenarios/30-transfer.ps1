# Exercise the native Save dialog for each portable format. Read the files as
# a consumer would so an empty export or an export from the wrong work fails.
Click-Ui -Id study-rail-tools
Click-Ui -Id study-export
Click-Ui -Id export-data
Complete-FileDialog -Cancel
$exportDir = Join-Path $script:ProfileDir 'exports'
$null = New-Item -ItemType Directory -Path $exportDir -Force
foreach ($format in 'srt', 'vtt', 'csv', 'tsv', 'json', 'zip') {
    Click-Ui -Id "export-format-$format" -Enabled
    Click-Ui -Id export-data -Enabled
    $destination = Join-Path $exportDir "lesson.$format"
    Complete-FileDialog -Save -Paths @($destination)
    $null = Wait-Ui -Id export-data -Enabled
    $actualPath = Wait-UiState {
        $transferError = Find-Ui -Id transfer-error
        if ($transferError) { throw "The $format export failed with '$($transferError.Current.Name)'" }
        if (Find-Ui -Id transfer-result -Name 'Export complete') {
            $path = Find-Ui -Id export-path-0
            if ($path) { return $path.Current.Name }
        }
    } "the completed $format export path"
    if ($actualPath -cne $destination) {
        throw "Expected the $format export at '$destination' but Surtitle reported '$actualPath'"
    }
    $null = Wait-UiState { Test-Path -LiteralPath $destination -PathType Leaf } "the $format export"
    $null = Wait-Ui -Id reveal-export-0
    switch ($format) {
        { $_ -in 'srt','vtt' } {
            $contents = [IO.File]::ReadAllText($destination)
            if (-not $contents.Contains('-->') -or -not $contents.Contains('Window test: the first sentence.')) {
                throw "Exported $format omitted the current subtitle or its timing"
            }
        }
        { $_ -in 'csv','tsv' } {
            $delimiter = if ($format -eq 'tsv') { [char]9 } else { ',' }
            $rows = Import-Csv -LiteralPath $destination -Delimiter $delimiter
            if ('practice phrase' -notin $rows.term) { throw "Edited card missing from $format export" }
        }
        json {
            $archive = Get-Content -LiteralPath $destination -Raw | ConvertFrom-Json
            if ($script:MainTitle -notin $archive.media.title -or
                'practice phrase' -notin $archive.cards.term -or $archive.reviews.Count -ne 1) {
                throw 'The learning backup did not preserve the work, edited card and review'
            }
        }
        zip {
            $zip = [IO.Compression.ZipFile]::OpenRead($destination)
            try {
                if (-not $zip.GetEntry('learning.json') -or -not ($zip.Entries.FullName -like '*.wav')) {
                    throw 'The ZIP backup omitted learning data or the source audio clip'
                }
            } finally { $zip.Dispose() }
        }
    }
}
Click-Ui -Name Restore
Click-Ui -Id choose-backup
Complete-FileDialog -Cancel
Click-Ui -Id choose-backup -Enabled
Complete-FileDialog -Paths @((Join-Path $exportDir 'lesson.zip'))
Click-Ui -Id confirm-restore -Enabled
Wait-UiGone -Id confirm-restore
$null = Wait-Ui -Id transfer-result -Name 'Backup restored*' -LikeName
Click-Ui -Id close-transfer -Enabled
Wait-UiGone -Id close-transfer
# A restore rebuilds the Library from its new database in the same running
# process. Verify that state before a restart can mask a refresh failure.
$null = Wait-Ui -Id 'study-*' -Name $script:MainTitle -Type Button -Enabled
Restart-UiApp
$null = Wait-Ui -Name $script:MainTitle -Type Button
Click-Ui -Id notifications
$history = Wait-Ui -Id notification-history
$null = Wait-Ui -Root $history -Id notification-empty -Name 'No notifications'
Send-UiKeys '{ESC}'
Wait-UiGone -Id notification-history
Click-Ui -Id nav-cards
Click-Ui -Id notebook-cards
$null = Wait-Ui -Id 'edit-card-*' -Enabled
