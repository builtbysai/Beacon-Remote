# Installs, upgrades, repairs and uninstalls the Windows setup program in a throwaway profile and checks each step.
# Needs `cargo build --release` first (the three programs). Touches no real install: LOCALAPPDATA and APPDATA point
# into a temp folder and registry writes go under HKCU\Software\BeaconRemoteSetupTest. Nothing here needs
# administrator approval, so the trust step and the boot service are not covered (see docs/windows-agent.md).
[CmdletBinding()]
param()
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
$temp = Join-Path ([IO.Path]::GetTempPath()) ("beacon-setup-test-" + [guid]::NewGuid().ToString('N'))
$payload = Join-Path $temp 'payload'
$profileRoot = Join-Path $temp 'profile'
$key = 'HKCU:\Software\BeaconRemoteSetupTest'
$ownsRegistry = $false
function Check($condition, $message) { if (-not $condition) { throw "FAIL $message" }; Write-Host "PASS $message" }
try {
    if (Test-Path -LiteralPath $key) { throw 'The installer test registry target already exists; preserve it for inspection before retrying.' }
    New-Item -ItemType Directory -Force $payload, "$profileRoot\Local\BeaconRemote\updates", "$profileRoot\Roaming" | Out-Null
    foreach ($name in 'beacon-remote-agent.exe', 'beacon-remote-host.exe', 'beacon-remote-session.exe') {
        $source = Join-Path $repo "target\release\$name"
        if (-not (Test-Path $source)) { throw "Build $name first: cargo build --release" }
        Copy-Item $source $payload
    }
    # Builds a setup program that carries the payload and a manifest naming this commit, and keeps a copy of it.
    function Build-Setup($commit) {
        ('{"kind":"beacon-remote-development-v2","commit":"' + $commit + '","files":[]}') | Set-Content "$payload\manifest.json"
        Push-Location $repo
        try {
            $env:BEACON_PAYLOAD_DIR = $payload
            cargo build --release -p beacon-remote-setup
            if ($LASTEXITCODE -ne 0) { throw 'setup build failed' }
        } finally { Remove-Item Env:BEACON_PAYLOAD_DIR -ErrorAction SilentlyContinue; Pop-Location }
        $copy = Join-Path $temp "setup-$commit.exe"
        Copy-Item (Join-Path $repo 'target\release\beacon-remote-setup.exe') $copy
        return $copy
    }
    $setup = Build-Setup '0123456789abcdef0123456789abcdef01234567'
    $setupNext = Build-Setup 'fedcba9876543210fedcba9876543210fedcba98'
    $env:LOCALAPPDATA = "$profileRoot\Local"
    $env:APPDATA = "$profileRoot\Roaming"
    $env:BEACON_SETUP_SANDBOX = '1'
    $ownsRegistry = $true
    Set-Content "$profileRoot\Local\BeaconRemote\identity.dpapi" 'saved sign-in'
    $install = "$profileRoot\Local\Programs\Beacon Remote"
    $link = "$profileRoot\Roaming\Microsoft\Windows\Start Menu\Programs\Beacon Remote.lnk"
    $realHost = (Get-FileHash "$payload\beacon-remote-host.exe").Hash
    $realSession = (Get-FileHash "$payload\beacon-remote-session.exe").Hash

    # A program running from the install folder locks its own file. Stand in for the host with a harmless
    # long-running program under the host's name, so replacing it proves the installer stops what it must.
    function Start-StandIn {
        Copy-Item "$env:SystemRoot\System32\PING.EXE" "$install\beacon-remote-host.exe" -Force
        $process = Start-Process "$install\beacon-remote-host.exe" -ArgumentList '-t', '127.0.0.1' -WindowStyle Hidden -PassThru
        Start-Sleep 1
        Check (-not $process.HasExited) 'a program is running from the install folder'
        return $process
    }

    Start-Process $setup -ArgumentList '--silent' -WindowStyle Hidden -Wait
    foreach ($name in 'beacon-remote-agent.exe', 'beacon-remote-host.exe', 'beacon-remote-session.exe', 'manifest.json', 'Uninstall Beacon Remote.exe') {
        Check (Test-Path "$install\$name") "installed $name"
    }
    $target = (New-Object -ComObject WScript.Shell).CreateShortcut($link).TargetPath
    Check ($target -eq "$install\beacon-remote-host.exe") 'Start menu shortcut opens the host'
    $entry = Get-ItemProperty "$key\Uninstall"
    Check ($entry.DisplayName -eq 'Beacon Remote' -and $entry.DisplayVersion -eq '0.1.0 (01234567)') 'Apps and features entry with version'
    Check ((Get-ItemProperty "$key\Run").BeaconRemoteHost -eq "`"$install\beacon-remote-host.exe`" --background") 'start at sign-in is on by default'

    Start-Process $setup -ArgumentList '--silent' -WindowStyle Hidden -Wait
    Check (Test-Path "$install\beacon-remote-host.exe") 'installing again over an install works'

    # Upgrade: a newer build replaces the programs while the old host runs, shows the new version,
    # and keeps the owner's choice not to start at sign-in.
    $running = Start-StandIn
    Remove-ItemProperty "$key\Run" -Name BeaconRemoteHost
    Start-Process $setupNext -ArgumentList '--silent' -WindowStyle Hidden -Wait
    $running.Refresh()
    Check $running.HasExited 'upgrade stops the host that was running'
    Check ((Get-FileHash "$install\beacon-remote-host.exe").Hash -eq $realHost) 'upgrade replaces the host that was running'
    Check ((Get-ItemProperty "$key\Uninstall").DisplayVersion -eq '0.1.0 (fedcba98)') 'upgrade shows the new version'
    $run = Get-ItemProperty "$key\Run" -ErrorAction SilentlyContinue
    Check (-not $run -or -not $run.PSObject.Properties['BeaconRemoteHost']) 'upgrade keeps start at sign-in off when the owner turned it off'
    Check ((Get-Content "$install\manifest.json" -Raw) -match 'fedcba98') 'upgrade writes the new manifest'

    # Repair: running setup again restores a damaged install.
    Remove-Item "$install\beacon-remote-host.exe"
    Set-Content "$install\beacon-remote-session.exe" 'damaged'
    Start-Process $setupNext -ArgumentList '--silent' -WindowStyle Hidden -Wait
    Check ((Get-FileHash "$install\beacon-remote-host.exe").Hash -eq $realHost) 'repair restores a missing program'
    Check ((Get-FileHash "$install\beacon-remote-session.exe").Hash -eq $realSession) 'repair restores a damaged program'
    Check (Test-Path "$profileRoot\Local\BeaconRemote\identity.dpapi") 'upgrade and repair keep the saved sign-in'

    Set-Content "$install\keep.txt" 'not ours'
    $saved = "$profileRoot\Local\BeaconRemote"
    Set-Content "$saved\keep.txt" 'not ours'
    New-Item -ItemType Directory -Force "$saved\updates\abcdef12" | Out-Null
    foreach ($name in 'access.dpapi', 'browsers.dpapi', 'presence.lock', 'removal.server', 'clipboard-mode.txt', 'clipboard-last-write.txt', 'tray-told.txt', 'drive-folder.txt', 'print-printers.txt', 'updates\abcdef12\package.zip') { Set-Content "$saved\$name" 'ours' }
    $running = Start-StandIn
    Start-Process "$install\Uninstall Beacon Remote.exe" -ArgumentList '--uninstall', '--silent' -WindowStyle Hidden -Wait
    $running.Refresh()
    Check $running.HasExited 'uninstall stops the host that was running'
    Start-Sleep 5
    Check (((Get-ChildItem $saved -Force).Name -join ',') -eq 'keep.txt') 'uninstall removes the saved sign-in and settings, and only those'
    Remove-Item -LiteralPath $saved -Recurse
    Check (-not (Test-Path $link)) 'uninstall removes the shortcut'
    Check (-not (Test-Path "$key\Uninstall")) 'uninstall removes the Apps and features entry'
    $run = Get-ItemProperty "$key\Run" -ErrorAction SilentlyContinue
    Check (-not $run -or -not $run.PSObject.Properties['BeaconRemoteHost']) 'uninstall removes start at sign-in'
    Check (-not (Test-Path "$install\beacon-remote-host.exe")) 'uninstall removes the programs'
    Check (Test-Path "$install\keep.txt") 'uninstall leaves files it did not create'
    # Removal by the account owner (ADR 0039): the host that was told to remove itself starts the same uninstaller with
    # --removed-by-owner, which asks nothing. Install again, keep a program running, and check the same things go.
    New-Item -ItemType Directory -Force "$profileRoot\Local\BeaconRemote" | Out-Null
    Set-Content "$profileRoot\Local\BeaconRemote\identity.dpapi" 'saved sign-in'
    Start-Process $setupNext -ArgumentList '--silent' -WindowStyle Hidden -Wait
    Check (Test-Path "$install\Uninstall Beacon Remote.exe") 'a second install puts the uninstaller back'
    $running = Start-StandIn
    $originalLink = [IO.File]::ReadAllBytes($link)
    try {
        Set-Content $link 'different application'
        $changed = Start-Process "$install\Uninstall Beacon Remote.exe" -ArgumentList '--uninstall','--removed-by-owner','--silent' -PassThru -Wait
        Check ($changed.ExitCode -ne 0 -and (Test-Path $link)) 'a changed shortcut blocks owner cleanup'
    } finally { [IO.File]::WriteAllBytes($link,$originalLink) }
    Set-Content "$install\update.log" 'update diagnostic'
    $agent = "$install\beacon-remote-agent.exe"
    Move-Item $agent "$agent.held"
    try {
        $missing = Start-Process "$install\Uninstall Beacon Remote.exe" -ArgumentList '--uninstall', '--removed-by-owner', '--silent' -PassThru -Wait
        Check ($missing.ExitCode -ne 0) 'missing agent cannot confirm removal'
        Check (Test-Path "$saved\identity.dpapi") 'missing agent preserves the pairing for repair'
    } finally { Move-Item "$agent.held" $agent }
    $received = "$profileRoot\Local\Downloads\Beacon Remote"
    New-Item -ItemType Directory -Force $received | Out-Null
    $partial = 'BeaconRemote-part-' + ('a' * 64) + '.beaconpart'
    foreach ($name in 'whole.txt', 'mine.beaconpart', $partial) { Set-Content "$received\$name" 'received' }
    Start-Process "$install\Uninstall Beacon Remote.exe" -ArgumentList '--uninstall', '--removed-by-owner', '--silent' -WindowStyle Hidden -Wait
    $running.Refresh()
    Check (-not (Test-Path "$received\$partial")) 'the Beacon partial was removed'
    Check ((Test-Path "$received\whole.txt") -and (Test-Path "$received\mine.beaconpart")) 'personal files including ambiguous suffixes stay'
    Check $running.HasExited 'removal by the owner stops the host that was running'
    Check (-not (Test-Path "$install\update.log")) 'owner cleanup removes the update log'
    Start-Sleep 5
    Check (-not (Test-Path "$profileRoot\Local\BeaconRemote")) 'removal by the owner removes the saved sign-in'
    Check (-not (Test-Path $link)) 'removal by the owner removes the shortcut'
    Check (-not (Test-Path "$key\Uninstall")) 'removal by the owner removes the Apps and features entry'
    Check (-not (Test-Path "$install\beacon-remote-host.exe")) 'removal by the owner removes the programs'
    Check (Test-Path "$install\keep.txt") 'removal by the owner leaves files it did not create'

    # An interrupted removal (ADR 0081): one of our files cannot be deleted yet. What is needed to finish stays, the next
    # sign-in is told to carry on, and doing so removes the rest.
    function Get-RunValue($name) {
        $run = Get-ItemProperty "$key\Run" -ErrorAction SilentlyContinue
        if ($run -and $run.PSObject.Properties[$name]) { $run.$name }
    }
    function Install-Removed {
        New-Item -ItemType Directory -Force $saved | Out-Null
        Start-Process $setupNext -ArgumentList '--silent' -WindowStyle Hidden -Wait
        Set-Content "$saved\identity.dpapi" 'saved sign-in'
        Set-Content "$saved\removal.ordered" 'machine' -NoNewline
        $held = [IO.File]::Open("$install\beacon-remote-session.exe", 'Open', 'Read', 'Read')
        try { Start-Process "$install\Uninstall Beacon Remote.exe" -ArgumentList '--uninstall', '--removed-by-owner', '--silent' -WindowStyle Hidden -Wait }
        finally { $held.Dispose() }
    }
    Install-Removed
    Check (-not (Test-Path "$install\beacon-remote-host.exe")) 'an interrupted removal already removed the host'
    foreach ($path in "$install\beacon-remote-agent.exe", "$install\Uninstall Beacon Remote.exe", "$saved\identity.dpapi", "$saved\removal.ordered") {
        Check (Test-Path $path) "an interrupted removal keeps what it needs to finish: $(Split-Path $path -Leaf)"
    }
    Check ((Get-RunValue BeaconRemoteRemoval) -eq "`"$install\Uninstall Beacon Remote.exe`" --uninstall --removed-by-owner --silent") 'it carries on at the next sign-in'
    Start-Process "$install\Uninstall Beacon Remote.exe" -ArgumentList '--uninstall', '--removed-by-owner', '--silent' -WindowStyle Hidden -Wait
    Start-Sleep 5
    Check (-not (Test-Path $saved)) 'carrying on removes the saved sign-in'
    Check (-not (Test-Path "$install\beacon-remote-agent.exe") -and -not (Test-Path "$install\Uninstall Beacon Remote.exe")) 'carrying on removes the last programs'
    Check (-not (Get-RunValue BeaconRemoteRemoval)) 'a finished removal does not start again'
    Check (Test-Path "$install\keep.txt") 'a repeated removal leaves files it did not create'

    # Owner removal exits without a modal. Delayed deletion must not take a fresh installation.
    Start-Process $setupNext -ArgumentList '--silent' -WindowStyle Hidden -Wait
    $last = Start-Process "$install\Uninstall Beacon Remote.exe" -ArgumentList '--uninstall', '--removed-by-owner' -PassThru
    for ($i = 0; $i -lt 60 -and (Test-Path "$key\Uninstall"); $i++) { Start-Sleep -Milliseconds 500 }
    Start-Sleep 2
    Check ($last.WaitForExit(10000)) 'owner removal has no blocking success dialog'
    Check (-not (Get-ChildItem $install -Filter '*Beacon*')) 'no Beacon programs remain in the install folder'
    Start-Process $setupNext -ArgumentList '--silent' -WindowStyle Hidden -Wait
    Start-Sleep 5
    Check (Test-Path "$install\Uninstall Beacon Remote.exe") 'installing again keeps its own uninstaller'

    Start-Sleep 5
    Check (-not (Test-Path (Join-Path $install "Uninstall Beacon Remote.$($last.Id).old"))) 'the finished uninstaller is gone after exit'
    Start-Process "$install\Uninstall Beacon Remote.exe" -ArgumentList '--uninstall', '--silent' -WindowStyle Hidden -Wait
    Start-Sleep 5

    # Installing again before an interrupted removal finished: a fresh start that the old removal cannot take away.
    Install-Removed
    Set-Content "$saved\clipboard-mode.txt" 'button'
    Start-Process $setupNext -ArgumentList '--silent' -WindowStyle Hidden -Wait
    Check (Test-Path "$install\beacon-remote-host.exe") 'installing over an interrupted removal works'
    Check (-not (Test-Path "$saved\identity.dpapi") -and -not (Test-Path "$saved\removal.ordered")) 'the removed pairing does not come back'
    Check (-not (Get-RunValue BeaconRemoteRemoval)) 'the old removal cannot take the new install'
    Check ([bool](Get-RunValue BeaconRemoteHost)) 'the new install starts at sign-in'
    Start-Process "$install\Uninstall Beacon Remote.exe" -ArgumentList '--uninstall', '--silent' -WindowStyle Hidden -Wait
    Start-Sleep 5
    Check (-not (Test-Path $saved)) 'and it can be uninstalled again'
    Write-Host 'Installer check passed.'
} finally {
    if ($ownsRegistry -and (Test-Path -LiteralPath $key)) { Remove-Item -LiteralPath $key -Recurse -ErrorAction SilentlyContinue }
    if (Test-Path -LiteralPath $temp) {
        $resolvedTemp = [IO.Path]::GetFullPath($temp)
        $tempParent = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\') + '\'
        if (-not $resolvedTemp.StartsWith($tempParent, [StringComparison]::OrdinalIgnoreCase) -or
            [IO.Path]::GetFileName($resolvedTemp) -notmatch '^beacon-setup-test-[a-f0-9]{32}$' -or
            ((Get-Item -LiteralPath $resolvedTemp -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'Installer test cleanup refused an unexpected target.'
        }
        Remove-Item -LiteralPath $resolvedTemp -Recurse -Force -ErrorAction SilentlyContinue
    }
}
