# Builds the lab's virtual Windows computer, a stand-in for the lab laptop when it is away: a Hyper-V machine that takes
# the same SSH-driven scripts (lab.mjs, deploy-lab.sh, e2e.mjs). What it cannot stand in for is in README.md.
#
#   1. As yourself:    New-LabVm.ps1 -Prepare                  makes the SSH key and the two passwords (private root)
#   2. Elevated, once: New-LabVm.ps1 -Create -Iso <windows.iso>
#   3. As yourself:    ssh beacon-lab-vm                       (about five minutes later; see README.md for the alias)
#   Elevated:          New-LabVm.ps1 -Remove                   removes this machine, its disk and its network switch only
#
# The machine has a private network to this computer only (10.78.0.0/24): no internet, no route to the home network.
# Its SSH server takes one key, from this computer only. Accounts: BeaconLab (administrator, for the scripts) and
# BeaconTest (standard, the "owner" being tested). Nothing here changes this computer's own accounts or SSH server.
[CmdletBinding()]
param(
    [Parameter(ParameterSetName = 'Prepare', Mandatory)][switch]$Prepare,
    [Parameter(ParameterSetName = 'Create', Mandatory)][switch]$Create,
    [Parameter(ParameterSetName = 'Create', Mandatory)][string]$Iso,
    [Parameter(ParameterSetName = 'Remove', Mandatory)][switch]$Remove,
    [string]$Folder = 'D:\BeaconLabVm',
    [string]$PrivateRoot = $(if ($env:BEACON_PRIVATE_DIR) { $env:BEACON_PRIVATE_DIR } else { 'D:\Beacon-Secrets' })
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$name = 'BeaconLabVm'
$switchName = 'BeaconLabVm'
$marker = 'Created by Beacon Remote scripts/lab/New-LabVm.ps1'
$hostAddress = '10.78.0.1'
$guestAddress = '10.78.0.2'
$private = Join-Path $PrivateRoot 'remote\lab\vm'
$key = Join-Path $private 'id_ed25519'
$disk = Join-Path $Folder 'windows.vhdx'

function New-Password {
    $bytes = New-Object byte[] 24
    $random = [Security.Cryptography.RandomNumberGenerator]::Create()
    $random.GetBytes($bytes)
    $random.Dispose()
    # Letters and digits only, so it types the same on any keyboard layout; the ending meets the complexity rule.
    ([Convert]::ToBase64String($bytes) -replace '[^A-Za-z0-9]', '') + 'aA1'
}

# Marks a boot store file as a system store, as bcdboot does; without it Windows Setup refuses the store. It edits the
# file only, with Windows' own offline registry library: nothing is loaded into this computer's registry.
function Set-SystemStoreMark([string]$Store) {
    if (-not ('BeaconLab.OfflineHive' -as [type])) {
        Add-Type -Namespace BeaconLab -Name OfflineHive -MemberDefinition @'
[DllImport("offreg.dll", CharSet = CharSet.Unicode)] [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
public static extern int OROpenHive(string path, out IntPtr hive);
[DllImport("offreg.dll", CharSet = CharSet.Unicode)] [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
public static extern int ORCreateKey(IntPtr key, string name, string type, int options, IntPtr security, out IntPtr made, out int disposition);
[DllImport("offreg.dll", CharSet = CharSet.Unicode)] [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
public static extern int ORSetValue(IntPtr key, string name, int type, byte[] data, int length);
[DllImport("offreg.dll", CharSet = CharSet.Unicode)] [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
public static extern int ORSaveHive(IntPtr hive, string path, int major, int minor);
[DllImport("offreg.dll")] [DefaultDllImportSearchPaths(DllImportSearchPath.System32)] public static extern int ORCloseKey(IntPtr key);
[DllImport("offreg.dll")] [DefaultDllImportSearchPaths(DllImportSearchPath.System32)] public static extern int ORCloseHive(IntPtr hive);
'@
    }
    $check = { param($status, $step) if ($status -ne 0) { throw "Marking the boot store failed at $step (error $status)." } }
    $hive = [IntPtr]::Zero; $description = [IntPtr]::Zero; $disposition = 0
    $saved = "$Store.new"
    if (Test-Path -LiteralPath $saved) { Remove-Item -LiteralPath $saved -Force }
    & $check ([BeaconLab.OfflineHive]::OROpenHive($Store, [ref]$hive)) 'opening'
    try {
        & $check ([BeaconLab.OfflineHive]::ORCreateKey($hive, 'Description', $null, 0, [IntPtr]::Zero, [ref]$description, [ref]$disposition)) 'its description'
        $name0 = [Text.Encoding]::Unicode.GetBytes("BCD00000000`0")
        & $check ([BeaconLab.OfflineHive]::ORSetValue($description, 'KeyName', 1, $name0, $name0.Length)) 'KeyName'
        foreach ($flag in 'System', 'TreatAsSystem') {
            & $check ([BeaconLab.OfflineHive]::ORSetValue($description, $flag, 4, [BitConverter]::GetBytes([int]1), 4)) $flag
        }
        & $check ([BeaconLab.OfflineHive]::ORSaveHive($hive, $saved, 6, 1)) 'saving'
    } finally {
        if ($description -ne [IntPtr]::Zero) { [void][BeaconLab.OfflineHive]::ORCloseKey($description) }
        [void][BeaconLab.OfflineHive]::ORCloseHive($hive)
    }
    Get-ChildItem -LiteralPath (Split-Path $Store) -Filter "$(Split-Path $Store -Leaf)*" -Force |
        Where-Object { $_.Name -eq (Split-Path $Store -Leaf) -or $_.Name -like '*.LOG*' } | Remove-Item -Force
    Move-Item -LiteralPath $saved -Destination $Store
}

# For Windows builds (seen on 26300) whose bcdboot loads a new store under the registry name this computer's own store
# already has (c0000035). bcdedit gives a new store a name of its own. Every call names the new disk's store with
# /store: without it, bcdedit would change this computer's own boot settings.
function Write-BootStore([string]$System, [string]$Windows, [string]$Store) {
    $manager = "$Windows\Windows\Boot\EFI\bootmgfw.efi"
    if (-not (Test-Path -LiteralPath $manager)) { throw 'The Windows image has no boot manager.' }
    New-Item -ItemType Directory -Force -Path "$System\EFI\Microsoft\Boot", "$System\EFI\Boot" | Out-Null
    Copy-Item -LiteralPath $manager -Destination "$System\EFI\Microsoft\Boot\bootmgfw.efi" -Force
    Copy-Item -LiteralPath $manager -Destination "$System\EFI\Boot\bootx64.efi" -Force
    Get-ChildItem -LiteralPath "$System\EFI\Microsoft\Boot" -Force | Where-Object Name -match '^BCD($|\.)' | Remove-Item -Force
    $loader = "{$([guid]::NewGuid())}"
    $steps = @(
        , @('/createstore', $Store)
        , @('/store', $Store, '/create', '{bootmgr}', '/d', 'Windows Boot Manager')
        # hd_partition, not partition: the latter would record the disk file's path on this computer.
        , @('/store', $Store, '/set', '{bootmgr}', 'device', "hd_partition=$System")
        , @('/store', $Store, '/set', '{bootmgr}', 'path', '\EFI\Microsoft\Boot\bootmgfw.efi')
        , @('/store', $Store, '/set', '{bootmgr}', 'locale', 'en-US')
        , @('/store', $Store, '/create', $loader, '/d', 'Windows', '/application', 'osloader')
        , @('/store', $Store, '/set', $loader, 'device', "hd_partition=$Windows")
        , @('/store', $Store, '/set', $loader, 'osdevice', "hd_partition=$Windows")
        , @('/store', $Store, '/set', $loader, 'path', '\Windows\system32\winload.efi')
        , @('/store', $Store, '/set', $loader, 'systemroot', '\Windows')
        , @('/store', $Store, '/set', $loader, 'locale', 'en-US')
        , @('/store', $Store, '/set', '{bootmgr}', 'default', $loader)
        , @('/store', $Store, '/set', '{bootmgr}', 'displayorder', $loader)
        , @('/store', $Store, '/enum', 'all')
    )
    foreach ($step in $steps) {
        $ErrorActionPreference = 'Continue'
        $said = & "$env:WINDIR\System32\bcdedit.exe" @step 2>&1 | ForEach-Object { "$_" }
        $code = $LASTEXITCODE
        $ErrorActionPreference = 'Stop'
        if ($code -ne 0) { throw "bcdedit $step failed (exit $code): $said" }
    }
    $said
    Set-SystemStoreMark $Store
}

if ($Prepare) {
    if (Test-Path -LiteralPath $private) { throw "$private already exists; not replacing its key and passwords." }
    if (-not (Test-Path -LiteralPath $PrivateRoot -PathType Container)) { throw 'The private root is missing.' }
    New-Item -ItemType Directory -Path $private | Out-Null
    # Windows PowerShell drops an empty argument, so the empty passphrase is passed as a quoted pair.
    & ssh-keygen.exe -q -t ed25519 -N '""' -C 'beacon-lab-vm' -f $key
    if ($LASTEXITCODE -ne 0) { throw 'ssh-keygen failed' }
    foreach ($account in 'admin', 'test') {
        # Without a byte-order mark, which Node's JSON.parse refuses.
        [IO.File]::WriteAllText((Join-Path $private "$account-account.json"), (@{ password = New-Password } | ConvertTo-Json))
    }
    "Prepared $private."
    return
}

$principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Hyper-V needs administrator rights: run this step from an elevated Windows PowerShell.'
}
$existing = Get-VM -Name $name -ErrorAction SilentlyContinue

if ($Remove) {
    if ($existing) {
        if ($existing.Notes -ne $marker) { throw "$name was not made by this script; left alone." }
        if ($existing.State -ne 'Off') { Stop-VM -Name $name -TurnOff -Force }
        $paths = @(Get-VMHardDiskDrive -VMName $name | ForEach-Object Path)
        Remove-VM -Name $name -Force
        foreach ($path in $paths) {
            # Checkpoint disks (.avhdx) sit beside the main one; nothing outside the folder is touched.
            if ([IO.Path]::GetDirectoryName($path) -eq $Folder -and (Test-Path -LiteralPath $path)) { Remove-Item -LiteralPath $path }
        }
        if (Test-Path -LiteralPath $disk) { Remove-Item -LiteralPath $disk }
    }
    $switch = Get-VMSwitch -Name $switchName -ErrorAction SilentlyContinue
    if ($switch -and $switch.Notes -eq $marker) { Remove-VMSwitch -Name $switchName -Force }
    'Removed. The key and passwords stay in the private root.'
    return
}

if ($existing) { throw "$name already exists. Use -Remove first." }
if (Test-Path -LiteralPath $disk) { throw "$disk already exists." }
if (-not (Test-Path -LiteralPath "$key.pub")) { throw 'Run -Prepare first.' }
$openssh = Join-Path $env:ProgramFiles 'OpenSSH'
if (-not (Test-Path -LiteralPath (Join-Path $openssh 'sshd.exe'))) { throw 'No OpenSSH server files on this computer to copy into the machine.' }
if ((Get-AuthenticodeSignature (Join-Path $openssh 'sshd.exe')).Status -ne 'Valid') { throw 'The OpenSSH server file is not validly signed.' }
$passwords = @{}
foreach ($account in 'admin', 'test') {
    $passwords[$account] = (Get-Content -LiteralPath (Join-Path $private "$account-account.json") -Raw | ConvertFrom-Json).password
}
$publicKey = (Get-Content -LiteralPath "$key.pub" -Raw).Trim()

New-Item -ItemType Directory -Force -Path $Folder | Out-Null
$image = Mount-DiskImage -ImagePath $Iso -PassThru
$mountedDisk = $null
try {
    $source = ($image | Get-Volume).DriveLetter + ':'
    if ((Get-AuthenticodeSignature "$source\setup.exe").Status -ne 'Valid') { throw 'The image does not hold signed Windows setup files.' }
    $wim = @("$source\sources\install.wim", "$source\sources\install.esd") | Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $wim) { throw 'No Windows image inside the ISO.' }
    $edition = Get-WindowsImage -ImagePath $wim | Where-Object { $_.ImageName -match 'Pro$|Enterprise' } | Select-Object -First 1
    if (-not $edition) { throw 'No Pro or Enterprise edition inside the ISO.' }
    "Installing $($edition.ImageName) into $disk (a few minutes)."

    New-VHD -Path $disk -SizeBytes 80GB -Dynamic | Out-Null
    $mountedDisk = Mount-VHD -Path $disk -Passthru
    $number = $mountedDisk.DiskNumber
    Initialize-Disk -Number $number -PartitionStyle GPT
    Get-Partition -DiskNumber $number -ErrorAction SilentlyContinue | Remove-Partition -Confirm:$false
    # An ordinary partition until its boot files are written: Windows need not give a system partition a drive letter.
    $efi = New-Partition -DiskNumber $number -Size 260MB -AssignDriveLetter
    $efi | Format-Volume -FileSystem FAT32 -NewFileSystemLabel 'System' -Confirm:$false | Out-Null
    New-Partition -DiskNumber $number -Size 16MB -GptType '{e3c9e316-0b5c-4db8-817d-f92df00215ae}' | Out-Null
    $windows = New-Partition -DiskNumber $number -UseMaximumSize -AssignDriveLetter
    $windows | Format-Volume -FileSystem NTFS -NewFileSystemLabel 'Windows' -Confirm:$false | Out-Null
    $target = "$($windows.DriveLetter):"
    Expand-WindowsImage -ImagePath $wim -Index $edition.ImageIndex -ApplyPath "$target\" | Out-Null
    # Without a valid /s, bcdboot would change this computer's own boot files: the letter must be on the new disk.
    $boot = Get-Partition -DiskNumber $number -PartitionNumber $efi.PartitionNumber
    if ("$($boot.DriveLetter)" -notmatch '^[D-Z]$' -or (Get-Volume -DriveLetter $boot.DriveLetter).FileSystemLabel -ne 'System' -or
        (Get-Partition -DriveLetter $boot.DriveLetter).DiskNumber -ne $number) { throw 'The new system partition has no drive letter of its own.' }
    $root = "$($boot.DriveLetter):"
    $store = "$root\EFI\Microsoft\Boot\BCD"
    # What it writes to its error stream is not a failure by itself; its exit code and the files are what count.
    $ErrorActionPreference = 'Continue'
    $said = & "$env:WINDIR\System32\bcdboot.exe" "$target\Windows" /s $root /f UEFI /v 2>&1 | ForEach-Object { "$_" }
    $code = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
    if ($code -ne 0 -or -not (Test-Path -LiteralPath $store) -or -not (Test-Path -LiteralPath "$root\EFI\Boot\bootx64.efi")) {
        "bcdboot could not finish (exit $code): $($said | Select-Object -Last 1). Writing the boot store with bcdedit."
        Write-BootStore -System $root -Windows $target -Store $store
    }
    Set-Partition -DiskNumber $number -PartitionNumber $efi.PartitionNumber -GptType '{c12a7328-f81f-11d2-ba4b-00a0c93ec93b}'

    Copy-Item -LiteralPath $openssh -Destination "$target\Program Files\OpenSSH" -Recurse
    New-Item -ItemType Directory -Force -Path "$target\Windows\Panther", "$target\Windows\Setup\Scripts" | Out-Null

    # Windows' own unattended setup: names the machine, makes the administrator, skips the first-run pages.
    $component = 'processorArchitecture="amd64" publicKeyToken="31bf3856ad364e35" language="neutral" versionScope="nonSxS"'
    @"
<?xml version="1.0" encoding="utf-8"?>
<unattend xmlns="urn:schemas-microsoft-com:unattend" xmlns:wcm="http://schemas.microsoft.com/WMIConfig/2002/State">
  <settings pass="specialize">
    <component name="Microsoft-Windows-Shell-Setup" $component><ComputerName>BEACON-LAB-VM</ComputerName></component>
  </settings>
  <settings pass="oobeSystem">
    <component name="Microsoft-Windows-International-Core" $component>
      <InputLocale>en-US</InputLocale><SystemLocale>en-US</SystemLocale><UILanguage>en-US</UILanguage><UserLocale>en-US</UserLocale>
    </component>
    <component name="Microsoft-Windows-Shell-Setup" $component>
      <OOBE>
        <HideEULAPage>true</HideEULAPage><HideOnlineAccountScreens>true</HideOnlineAccountScreens>
        <HideWirelessSetupInOOBE>true</HideWirelessSetupInOOBE><ProtectYourPC>3</ProtectYourPC>
      </OOBE>
      <UserAccounts><LocalAccounts>
        <LocalAccount wcm:action="add"><Name>BeaconLab</Name><Group>Administrators</Group><Password><Value>$($passwords.admin)</Value><PlainText>true</PlainText></Password></LocalAccount>
        <LocalAccount wcm:action="add"><Name>BeaconTest</Name><Group>Users</Group><Password><Value>$($passwords.test)</Value><PlainText>true</PlainText></Password></LocalAccount>
      </LocalAccounts></UserAccounts>
    </component>
  </settings>
</unattend>
"@ | Set-Content -LiteralPath "$target\Windows\Panther\unattend.xml" -Encoding utf8

    # Runs once inside the machine, as SYSTEM, before anyone signs in.
    '@powershell.exe -NoProfile -ExecutionPolicy Bypass -File C:\Windows\Setup\Scripts\beacon-lab.ps1 > C:\Windows\Setup\Scripts\beacon-lab.log 2>&1' |
        Set-Content -LiteralPath "$target\Windows\Setup\Scripts\SetupComplete.cmd" -Encoding ascii
    @"
`$ErrorActionPreference = 'Continue'
Remove-Item C:\Windows\Panther\unattend.xml -Force -ErrorAction SilentlyContinue
`$adapter = Get-NetAdapter | Where-Object Status -eq Up | Select-Object -First 1
New-NetIPAddress -InterfaceIndex `$adapter.ifIndex -IPAddress $guestAddress -PrefixLength 24
Get-LocalUser BeaconLab, BeaconTest | Set-LocalUser -PasswordNeverExpires `$true
powercfg /change standby-timeout-ac 0
powercfg /change monitor-timeout-ac 0
`$ssh = 'C:\ProgramData\ssh'
New-Item -ItemType Directory -Force `$ssh | Out-Null
icacls `$ssh /inheritance:r /grant '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' '*S-1-5-11:(OI)(CI)RX'
Set-Content "`$ssh\administrators_authorized_keys" 'from="$hostAddress" $publicKey' -Encoding ascii
icacls "`$ssh\administrators_authorized_keys" /inheritance:r /grant '*S-1-5-18:F' '*S-1-5-32-544:F'
Set-Content "`$ssh\sshd_config" @('ListenAddress $guestAddress', 'PasswordAuthentication no', 'KbdInteractiveAuthentication no', 'AllowUsers beaconlab', 'Subsystem sftp "C:/Program Files/OpenSSH/sftp-server.exe"', 'AuthorizedKeysFile __PROGRAMDATA__/ssh/administrators_authorized_keys') -Encoding ascii
& 'C:\Program Files\OpenSSH\ssh-keygen.exe' -A
Get-ChildItem `$ssh -Filter 'ssh_host_*_key' | ForEach-Object { icacls `$_.FullName /inheritance:r /grant '*S-1-5-18:F' '*S-1-5-32-544:F' }
New-NetFirewallRule -Name BeaconLab-ssh -DisplayName 'Beacon lab SSH' -Direction Inbound -Protocol TCP -LocalPort 22 -RemoteAddress $hostAddress -Action Allow -Profile Any
New-Service -Name sshd -BinaryPathName '"C:\Program Files\OpenSSH\sshd.exe"' -StartupType Automatic -DependsOn Tcpip
sc.exe failure sshd reset= 60 actions= restart/5000/restart/5000/restart/5000
Start-Service sshd
"done `$(Get-Date -Format o)"
"@ | Set-Content -LiteralPath "$target\Windows\Setup\Scripts\beacon-lab.ps1" -Encoding utf8

    Dismount-VHD -Path $disk
    $mountedDisk = $null
} finally {
    if ($mountedDisk) { Dismount-VHD -Path $disk -ErrorAction SilentlyContinue }
    Dismount-DiskImage -ImagePath $Iso | Out-Null
}

if (-not (Get-VMSwitch -Name $switchName -ErrorAction SilentlyContinue)) {
    New-VMSwitch -Name $switchName -SwitchType Internal -Notes $marker | Out-Null
    New-NetIPAddress -InterfaceAlias "vEthernet ($switchName)" -IPAddress $hostAddress -PrefixLength 24 | Out-Null
}
New-VM -Name $name -Generation 2 -MemoryStartupBytes 6GB -VHDPath $disk -Path $Folder -SwitchName $switchName | Out-Null
Set-VM -Name $name -ProcessorCount 4 -StaticMemory -AutomaticStartAction Nothing -AutomaticStopAction ShutDown -AutomaticCheckpointsEnabled $false -Notes $marker
Set-VMVideo -VMName $name -ResolutionType Single -HorizontalResolution 1920 -VerticalResolution 1080
Start-VM -Name $name
"Started $name. Windows finishes setting itself up in a few minutes; then: ssh beacon-lab-vm"
