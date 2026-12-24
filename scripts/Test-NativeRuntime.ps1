# Fails if a Windows program needs a file that a clean Windows does not have. Reads the imports only; runs nothing.
[CmdletBinding()]
param([Parameter(Mandatory)][string[]]$Path)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'Native-Toolchain.ps1')
Initialize-BeaconNativeToolchain
foreach ($file in $Path) {
    if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { throw "Missing: $file" }
    $lines = & dumpbin.exe /nologo /dependents $file
    if ($LASTEXITCODE -ne 0) { throw "Could not read the imports of $file" }
    $imports = @($lines | Where-Object { $_ -match '^\s+(\S+\.(dll|drv))\s*$' } | ForEach-Object { $_.Trim() })
    if (-not $imports) { throw "No imports found in $file" }
    $missing = @($imports | Where-Object { $_ -match '^(vcruntime|msvcp|concrt|vcomp|api-ms-win-crt|ucrtbase)' })
    if ($missing) { throw "$(Split-Path $file -Leaf) needs files a clean Windows may not have: $($missing -join ', ')" }
    "$(Split-Path $file -Leaf): needs only Windows' own files"
}
