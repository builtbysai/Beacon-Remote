# One-shot child. No device key, executable path or signed receipt on the command line.
$ErrorActionPreference = 'Stop'
$reader = [IO.StreamReader]::new([Console]::OpenStandardInput(), [Text.Encoding]::UTF8)
$job = $reader.ReadToEnd() | ConvertFrom-Json
if (!$job) { exit 1 }
$parent = Get-Process -Id $job.pid -ErrorAction SilentlyContinue
if ($parent -and !$parent.WaitForExit(15000)) { exit 1 }
for ($i = 0; $i -lt 20; $i++) {
    try { [IO.File]::Delete($job.aside); break }
    catch { Start-Sleep -Milliseconds 500 }
}
function Assert-Absent([string]$path) {
    try { [void][IO.File]::GetAttributes($path) }
    catch [IO.FileNotFoundException] { return }
    catch [IO.DirectoryNotFoundException] { return }
    throw 'Removal is incomplete'
}
Assert-Absent $job.aside
foreach ($path in $job.paths) { Assert-Absent $path }
$hkcu = [Microsoft.Win32.Registry]::CurrentUser
foreach ($key in $job.registrations) {
    $registration = $hkcu.OpenSubKey($key)
    if ($registration) { $registration.Dispose(); exit 1 }
}
$run = $hkcu.OpenSubKey($job.run)
if ($run) {
    try {
        foreach ($value in $job.values) {
            if ($run.GetValueNames() -contains $value) { exit 1 }
        }
    } finally { $run.Dispose() }
}
try { [IO.Directory]::Delete($job.folder, $false) } catch [IO.IOException] { }
if ($job.sandbox) { exit 0 }
# Delivery can be suppressed by Windows. A cleanup receipt never asserts notification delivery.
try {
    Add-Type -AssemblyName System.Windows.Forms
    $icon = New-Object System.Windows.Forms.NotifyIcon
    $icon.Icon = [Drawing.SystemIcons]::Information
    $icon.Visible = $true
    $icon.ShowBalloonTip(4000, 'Beacon Remote', 'Removed successfully.', 'Info')
} catch { }
try {
    $body = $job.envelope.receipt | ConvertTo-Json -Compress
    $clock = [Diagnostics.Stopwatch]::StartNew()
    for ($i = 0; $i -lt 8 -and $clock.Elapsed.TotalSeconds -lt 85; $i++) {
        try {
            $reply = Invoke-RestMethod -Uri $job.envelope.endpoint -Method Post -Body $body -ContentType 'application/json' -MaximumRedirection 0 -TimeoutSec 10
            if ($reply.ok -eq $true) { break }
        } catch { }
        Start-Sleep -Seconds ([Math]::Min(12, 2 * ($i + 1)))
    }
    Start-Sleep -Seconds 5
} finally { if ($icon) { $icon.Dispose() } }
