# Local performance check (L3 gate of docs/development/testing.md, method of ADR-0006).
#
# Generates the fixture, builds winds, then runs the frame-timing probe through
# the window probe (tools/winds-probe/ui-smoke.mjs) and reports the verdict.
# Only frameWork, drawDuration and dirtyToPresent are accepted as -Criterion;
# presentInterval is observation only and is rejected with exit code 2
# (ADR-0006, WND-9 and WND-19). -Criterion is required because the acceptance
# line is a recorded decision, not a default of this script.
#
# The probe shows one window per run without taking focus (about 14 seconds at
# the default timeline) and quits by itself. Traces and summary.json are kept
# under .scratch\perf-runs\<stamp>-<scenario>\.
#
# ASCII only: PS 5.1 reads BOM-less scripts as ANSI (checked by scripts/ps1-ascii.mjs).
param(
    [string]$Criterion = "",
    [ValidateSet("typical-500")]
    [string]$Scenario = "typical-500",
    [ValidateRange(1, 10)]
    [int]$Runs = 3,
    [ValidateSet("dev", "quick", "release")]
    [string]$BuildProfile = "dev",
    [switch]$SkipBuild,
    [switch]$SkipFixture,
    [switch]$Json
)

Set-StrictMode -Version 2.0
$ErrorActionPreference = "Stop"

$Criteria = @("frameWork", "drawDuration", "dirtyToPresent")

function Write-Usage {
    Write-Output "Usage: perf-check.ps1 -Criterion frameWork|drawDuration|dirtyToPresent [-Scenario typical-500] [-Runs 3] [-BuildProfile dev|quick|release] [-SkipBuild] [-SkipFixture] [-Json]"
}

if ($Criterion -eq "presentInterval") {
    [Console]::Error.WriteLine("-Criterion presentInterval is rejected: presentInterval is observation only (ADR-0006); choose one of $($Criteria -join ', ').")
    Write-Usage
    exit 2
}

if ($Criteria -notcontains $Criterion) {
    [Console]::Error.WriteLine("-Criterion is required and must be one of: $($Criteria -join ', ').")
    Write-Usage
    exit 2
}

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path

if (-not $SkipFixture) {
    & (Join-Path $PSScriptRoot "new-fixture.ps1") -Profile $Scenario
    if ($LASTEXITCODE -ne 0) {
        [Console]::Error.WriteLine("new-fixture.ps1 failed with exit code $LASTEXITCODE.")
        exit 1
    }
}

if (-not $SkipBuild) {
    $CargoArgs = @("build", "-p", "winds")
    if ($BuildProfile -ne "dev") {
        $CargoArgs += "--profile"
        $CargoArgs += $BuildProfile
    }
    & cargo @CargoArgs
    if ($LASTEXITCODE -ne 0) {
        [Console]::Error.WriteLine("cargo build failed with exit code $LASTEXITCODE.")
        exit 1
    }
}

$Stamp = [DateTime]::UtcNow.ToString("yyyyMMdd-HHmmss")
$RunDir = Join-Path $RepoRoot ".scratch\perf-runs\$Stamp-$Scenario"
New-Item -ItemType Directory -Force -Path $RunDir | Out-Null
$StepsPath = Join-Path $RunDir "steps.json"
$Steps = '{"version":1,"steps":[{"type":"frame-timing","id":"perf-check","fixture":"' + $Scenario +
    '","runs":' + $Runs + ',"outDir":"' + ($RunDir -replace "\\", "/") + '"}]}'
[System.IO.File]::WriteAllText($StepsPath, $Steps, (New-Object System.Text.UTF8Encoding($false)))

$ProbeArgs = @(
    (Join-Path $RepoRoot "tools\winds-probe\ui-smoke.mjs"),
    "--steps", $StepsPath,
    "--criterion", $Criterion,
    "--profile", $BuildProfile
)
if ($Json) { $ProbeArgs += "--json" }
& node @ProbeArgs
exit $LASTEXITCODE
