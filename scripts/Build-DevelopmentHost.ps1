[CmdletBinding()]
param(
    # Fail instead of producing unsigned output when no signing certificate is available.
    [switch]$RequireSigning,
    # Deliberate separate sign-in media candidate; ordinary packages stay off.
    [switch]$SignInMedia,
    # ADR 0069 stage 4b: the network side in its sandboxed process. Lab builds only until its review.
    [switch]$NetworkBroker
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Push-Location $root
try {
    $commit = (& git rev-parse HEAD).Trim()
    if ($LASTEXITCODE -ne 0 -or $commit -notmatch '^[a-f0-9]{40}$') { throw 'Git build identity unavailable' }
    # Crash and error reports say which build they came from (crates/remote-core/src/failures.rs).
    $env:BEACON_SOURCE_COMMIT = $commit
    # The host refuses update feeds published before it was built (apps/windows-agent/src/update.rs).
    $env:BEACON_BUILD_SEQUENCE = [string][DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    $nativeChanges = & git status --porcelain -- apps/windows-agent apps/windows-camera apps/windows-session apps/windows-setup crates Cargo.toml Cargo.lock .cargo packaging/windows-development packaging/windows-trust scripts/Build-DevelopmentHost.ps1 scripts/Beacon-Signing.ps1 scripts/Native-Toolchain.ps1 scripts/Test-RemoteCi.ps1 scripts/Test-NativeRuntime.ps1
    if ($nativeChanges) { throw 'Commit and validate native changes before packaging exact-commit binaries' }
    if ($NetworkBroker -and -not $SignInMedia) { throw '-NetworkBroker needs -SignInMedia' }
    $variant = if ($SignInMedia) { '-signin-media' } else { '' }
    if ($NetworkBroker) { $variant += '-broker' }
    $output = Join-Path $root "dist\BeaconRemoteDevelopment-$($commit.Substring(0, 8))$variant"
    if (Test-Path -LiteralPath $output) { throw "Output exists; preserve/review it before rebuilding: $output" }
    # Keep the compiler available for the installer build after native CI restores its caller environment.
    . (Join-Path $PSScriptRoot 'Native-Toolchain.ps1')
    Initialize-BeaconNativeToolchain
    $signingScript = Join-Path $PSScriptRoot 'Beacon-Signing.ps1'
    $signed = [bool]$env:BEACON_SIGNING_PFX -or (Test-Path -LiteralPath (Join-Path $(if ($env:BEACON_PRIVATE_DIR) { $env:BEACON_PRIVATE_DIR } else { [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..\Beacon-Secrets')) }) 'remote\signing\windows\beacon-remote-codesign.pfx'))
    if (-not $signed -and $RequireSigning) { throw 'No signing certificate (run scripts\Beacon-Signing.ps1 -Action New)' }
    # The viewer's camera (ADR 0073) travels inside the agent, so it is built and signed first. Windows' camera service
    # loads it, so the C runtime goes inside it rather than being looked for on the computer.
    & cargo rustc -p beacon-camera-source --release --lib --locked --crate-type cdylib '--' -C target-feature=+crt-static
    if ($LASTEXITCODE -ne 0) { throw 'Camera build failed' }
    $camera = Join-Path "$output-camera" 'beacon_camera_source.dll'
    New-Item -ItemType Directory -Path "$output-camera" -Force | Out-Null
    Copy-Item -LiteralPath (Join-Path $root 'target\release\beacon_camera_source.dll') -Destination $camera -Force
    $trust = "$output-trust"
    if ($signed) {
        & $signingScript -Action Sign -Path $camera
        # The programs carry the public certificate, to trust it and to recognise each other by it (ADR 0081).
        & $signingScript -Action Package -Output $trust
        $env:BEACON_TRUST_DIR = $trust
    }
    $env:BEACON_CAMERA_DLL = $camera
    # Build both endpoint binaries from this exact native source before copying.
    & (Join-Path $PSScriptRoot 'Test-RemoteCi.ps1') -NativeOnly -SignInMedia:$SignInMedia -NetworkBroker:$NetworkBroker
    $buildInfo = & (Join-Path $root 'target\release\beacon-remote-agent.exe') build-info | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $buildInfo.signInMedia -ne [bool]$SignInMedia) { throw 'Native sign-in feature does not match the requested package variant' }
    $names = @('beacon-remote-agent.exe', 'beacon-remote-host.exe', 'beacon-remote-session.exe')
    foreach ($name in $names) {
        if (-not (Test-Path -LiteralPath (Join-Path $root "target\release\$name"))) { throw 'Run scripts/Test-RemoteCi.ps1 -NativeOnly before packaging' }
    }
    & (Join-Path $PSScriptRoot 'Test-NativeRuntime.ps1') -Path ($names | ForEach-Object { Join-Path $root "target\release\$_" })
    New-Item -ItemType Directory -Path $output | Out-Null
    foreach ($name in $names) { Copy-Item -LiteralPath (Join-Path $root "target\release\$name") -Destination $output }
    foreach ($name in @('Install.ps1', 'Uninstall.ps1', 'README.txt')) { Copy-Item -LiteralPath (Join-Path $root "packaging\windows-development\$name") -Destination $output }
    # Sign with Beacon Remote's own certificate (ADR 0035) before anything is hashed, so the update feed's SHA-256
    # and the installer carry the signed files. The key comes from the secrets folder or BEACON_SIGNING_PFX.
    if ($signed) {
        $toSign = @($names + @('Install.ps1', 'Uninstall.ps1')) | ForEach-Object { Join-Path $output $_ }
        & $signingScript -Action Sign -Path $toSign
    }
    $files = foreach ($name in @('beacon-remote-agent.exe', 'beacon-remote-host.exe', 'beacon-remote-session.exe', 'Uninstall.ps1')) {
        @{ name = $name; sha256 = (Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $output $name)).Hash }
    }
    $features = @()
    if ($SignInMedia) { $features = @('signin-media') }
    if ($NetworkBroker) { $features += 'network-broker' }
    @{kind = 'beacon-remote-development-v2'; commit = $commit; features = @($features); files = @($files)} | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $output 'manifest.json') -Encoding UTF8
    Compress-Archive -Path (Join-Path $output '*') -DestinationPath "$output.zip"
    Get-FileHash -Algorithm SHA256 -LiteralPath "$output.zip" | Format-List
    # The double-click installer carries the same three programs and manifest. The zip stays the update payload.
    $env:BEACON_PAYLOAD_DIR = $output
    try { & cargo build --release -p beacon-remote-setup; if ($LASTEXITCODE -ne 0) { throw 'Installer build failed' } } finally { Remove-Item Env:BEACON_PAYLOAD_DIR -ErrorAction SilentlyContinue }
    & (Join-Path $PSScriptRoot 'Test-NativeRuntime.ps1') -Path (Join-Path $root 'target\release\beacon-remote-setup.exe')
    $setup = Join-Path $root "dist\BeaconRemoteSetup-$($commit.Substring(0, 8))$variant.exe"
    Copy-Item -LiteralPath (Join-Path $root 'target\release\beacon-remote-setup.exe') -Destination $setup
    if ($signed) { & $signingScript -Action Sign -Path $setup }
    Get-FileHash -Algorithm SHA256 -LiteralPath $setup | Format-List
    if ($signed) {
        Write-Host "Signed installer: $setup (Beacon Remote's own certificate; trust files in $trust)"
    } else {
        Write-Host "Unsigned installer: $setup (create a certificate with scripts\Beacon-Signing.ps1 -Action New)"
    }
    Write-Host "Internal development package: $output.zip"
} finally { Remove-Item Env:BEACON_CAMERA_DLL, Env:BEACON_TRUST_DIR, Env:BEACON_SOURCE_COMMIT, Env:BEACON_BUILD_SEQUENCE -ErrorAction SilentlyContinue; Pop-Location }
