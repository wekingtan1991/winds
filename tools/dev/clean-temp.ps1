# Clears one-off artifacts under .scratch while keeping its README and the dev-hold pause marker.
param([switch]$DryRun)

$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$scratch = Join-Path $root ".scratch"

if (-not (Test-Path -LiteralPath $scratch)) {
    Write-Output "No .scratch directory."
    exit 0
}

$items = Get-ChildItem -LiteralPath $scratch -Force | Where-Object { $_.Name -ne "README.md" -and $_.Name -ne "dev-hold" }
foreach ($item in $items) {
    if ($DryRun) {
        Write-Output ("Would remove: " + $item.FullName)
    } else {
        Remove-Item -LiteralPath $item.FullName -Recurse -Force
    }
}
