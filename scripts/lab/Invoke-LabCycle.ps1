[CmdletBinding()]
param(
    # Skip the build and deploy the newest installer already built from this commit.
    [switch]$NoBuild,
    # Runs of the end-to-end test after deploying.
    [ValidateRange(1, 10)][int]$Runs = 1
)
# One lab iteration from the current commit: build the signed sign-in-media host, deploy it to the lab laptop, and run
# the end-to-end lock-to-desktop test. Needs Enter-Workspace, the lab backend, the tunnel keeper, and LAB_ADMIN_ROOT
# (the SSH account's BeaconLab folder on the laptop). Stops at the first failure and says which step failed.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
if (-not $env:LAB_ADMIN_ROOT) { throw 'Set LAB_ADMIN_ROOT to the BeaconLab folder of the SSH account on the laptop.' }
if (-not $env:LAB_REMOTE_ROOT) { $env:LAB_REMOTE_ROOT = 'C:/Users/BeaconTest/BeaconLab' }
if (-not $env:LAB_SIGNIN_LOG) { throw 'Set LAB_SIGNIN_LOG to the supervisor.log path on the laptop.' }
$commit = (git -C $root rev-parse --short=8 HEAD).Trim()
if (git -C $root status --porcelain -- apps crates) { throw 'Commit native changes first: the build refuses uncommitted sources.' }

& node (Join-Path $root 'scripts/lab/doctor.mjs')
if ($LASTEXITCODE -ne 0) { throw 'The lab is not fully reachable; see the doctor above.' }

if (-not $NoBuild) {
    # Never redirect this script's output: its toolchain probe writes to stderr and redirection turns that into an error.
    & (Join-Path $root 'scripts/Build-DevelopmentHost.ps1') -SignInMedia -RequireSigning
}
$setup = Get-ChildItem (Join-Path $root 'dist') -Filter "BeaconRemoteSetup-$commit*-signin-media.exe" |
    Sort-Object LastWriteTime | Select-Object -Last 1
if (-not $setup) { throw "No signed installer for $commit in dist." }

# Git Bash path form: D:\x\y.exe -> /d/x/y.exe (Windows PowerShell 5.1 has no script-block -replace).
$full = $setup.FullName -replace '\\', '/'
$env:LAB_SETUP = '/' + $full.Substring(0, 1).ToLower() + $full.Substring(2)
# Git Bash, not the WSL bash that Windows puts first on PATH.
$gitBash = Join-Path $env:ProgramFiles 'Git\bin\bash.exe'
if (-not (Test-Path -LiteralPath $gitBash)) { throw 'Git Bash not found under Program Files\Git.' }
& $gitBash ((Join-Path $root 'scripts/lab/deploy-lab.sh') -replace '\\', '/')
if ($LASTEXITCODE -ne 0) { throw 'Deploy failed.' }

$failed = 0
for ($run = 1; $run -le $Runs; $run++) {
    Write-Host "`n--- End-to-end run $run of $Runs ---"
    & node (Join-Path $root 'scripts/lab/e2e.mjs')
    if ($LASTEXITCODE -ne 0) { $failed++ }
}
Write-Host "`n$($Runs - $failed) of $Runs runs passed for $commit."
if ($failed) { exit 1 }
