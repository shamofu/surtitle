Click-Ui -Id nav-library
$hasMainMedia = Wait-UiState {
    if (Find-Ui -Id 'study-*' -Name $script:MainTitle -Type Button) { return 'registered' }
    if (Find-Ui -Id library-empty-action -Enabled) { return 'empty' }
} 'the Library contents before updating Settings'

Click-Ui -Id nav-settings
Click-Ui -Id settings-tab-appearance
Click-Ui -Name Light
Click-Ui -Name 'Reduce motion'
Click-Ui -Name 日本語
$null = Wait-Ui -Id settings-tab-appearance -Name 表示
Click-Ui -Name English
$null = Wait-Ui -Id settings-tab-appearance -Name Appearance

Click-Ui -Id settings-tab-ai
Click-Ui -Id vertex-credential-import
Complete-FileDialog -Cancel
Click-Ui -Id model-discovery -Enabled
Click-Ui -Id model-discovery-dismiss -Enabled -ViewportId settings-scroll
Wait-UiGone -Id model-discovery-dismiss
Click-Ui -Name OpenAI
$null = Wait-Ui -Id settings-apiKey
Click-Ui -Id model-discovery -Enabled
Click-Ui -Id model-discovery-dismiss -Enabled -ViewportId settings-scroll
Wait-UiGone -Id model-discovery-dismiss
Click-Ui -Name 'Vertex AI'
$null = Wait-Ui -Id vertex-credential-import -Enabled
Click-Ui -Id settings-tab-tools
Click-Ui -Name 'Rescan PATH' -Enabled
$null = Wait-Ui -Name 'Rescan PATH' -Enabled
Click-Ui -Name 'Check updates' -Enabled
$null = Wait-Ui -Name 'Check updates' -Enabled
Click-Ui -Id settings-tab-data
$null = Wait-Ui -Name 'Export or restore' -Enabled
Click-Ui -Id settings-tab-learning
$null = Wait-Ui -Id settings-learningLanguage

Restart-UiApp
$settings = (Get-Content (Join-Path $script:ProfileDir 'preferences.json') -Raw | ConvertFrom-Json).settings
if ($settings.theme -ne 'light' -or $settings.motionPreference -ne 'reduce' -or
    $settings.locale -ne 'en' -or $settings.activeProvider -ne 'vertex') {
    throw 'Appearance, language or AI service selection did not survive a restart'
}
if ($hasMainMedia -eq 'registered') {
    $null = Wait-Ui -Id 'study-*' -Name $script:MainTitle -Type Button
} else {
    $null = Wait-Ui -Id library-empty-action -Enabled
}
