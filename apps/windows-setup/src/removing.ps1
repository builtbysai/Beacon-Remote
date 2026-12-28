$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
$icon = New-Object System.Windows.Forms.NotifyIcon
try {
    $icon.Icon = [Drawing.SystemIcons]::Information
    $icon.Visible = $true
    $icon.ShowBalloonTip(4000, 'Beacon Remote', 'The account owner requested removal.', 'Info')
    Start-Sleep -Seconds 5
} finally { $icon.Dispose() }
