# Local performance check (L3 gate of docs/development/testing.md, method of ADR-0006).
#
# -Layer experience (default): generates the fixture, builds winds, then runs
# the experience probe through the window probe (tools/winds-probe/
# ui-smoke.mjs): the real paged list scrolls on a fixed timeline and a few
# folder switches run through the address bar. -Criterion accepts frameWork,
# drawDuration, dirtyToPresent and pageFill; presentInterval is observation
# only and is rejected with exit code 2 (ADR-0006, WND-9 and WND-19).
# -Criterion is required because the acceptance line is a recorded decision,
# not a default of this script.
#
# -Layer regression: the synthetic frame-timing probe with at least five runs,
# judged a second time against the local rolling baseline
# (%LOCALAPPDATA%\Winds\perf-baselines) by tools/perf/regression.mjs: the
# regression verdict is REGRESSED, STABLE or INVALID and a stable session
# rolls the baseline forward. Only frameWork, drawDuration and dirtyToPresent
# are accepted as -Criterion there.
#
# -Layer arch: the architecture layer of ADR-0006. One product session opens
# the small and the over-scale fixture directory in turn and the increment
# difference is judged (arch-scale step). The over-scale fixture is generated
# fresh when missing and always removed after the run; -Criterion does not
# apply and is rejected.
#
# The probe shows one window per run without taking focus (about 40 seconds at
# the experience timeline) and quits by itself. Traces and summary.json are
# kept under .scratch\perf-runs\<stamp>-<scenario>\.
#
# ASCII only: PS 5.1 reads BOM-less scripts as ANSI (checked by scripts/ps1-ascii.mjs).
param(
    [ValidateSet("experience", "regression", "arch")]
    [string]$Layer = "experience",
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

$FrameCriteria = @("frameWork", "drawDuration", "dirtyToPresent")
$ExperienceCriteria = $FrameCriteria + @("pageFill")
$ArchFixture = "arch"

function Write-Usage {
    Write-Output "Usage: perf-check.ps1 [-Layer experience|regression|arch] [-Criterion frameWork|drawDuration|dirtyToPresent|pageFill] [-Scenario typical-500] [-Runs 1..10] [-BuildProfile dev|quick|release] [-SkipBuild] [-SkipFixture] [-Json]"
}

if ($Layer -eq "arch") {
    if ($Criterion -ne "") {
        [Console]::Error.WriteLine("-Criterion does not apply to the arch layer; the increment difference is the recorded verdict.")
        Write-Usage
        exit 2
    }
} else {
    if ($Criterion -eq "presentInterval") {
        [Console]::Error.WriteLine("-Criterion presentInterval is rejected: presentInterval is observation only (ADR-0006); choose one of $($ExperienceCriteria -join ', ').")
        Write-Usage
        exit 2
    }
    $Accepted = if ($Layer -eq "experience") { $ExperienceCriteria } else { $FrameCriteria }
    if ($Accepted -notcontains $Criterion) {
        [Console]::Error.WriteLine("-Criterion is required for the $Layer layer and must be one of: $($Accepted -join ', ').")
        Write-Usage
        exit 2
    }
    if ($Layer -eq "regression" -and $Runs -lt 5) {
        # ADR-0006: a comparison samples at least five times and takes the median.
        Write-Output "The regression layer compares at least five runs; -Runs was raised from $Runs to 5."
        $Runs = 5
    }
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
$RunDir = Join-Path $RepoRoot ".scratch\perf-runs\$Stamp-$Layer-$Scenario"
New-Item -ItemType Directory -Force -Path $RunDir | Out-Null
$StepsPath = Join-Path $RunDir "steps.json"

function Worst-Exit([int[]]$Codes) {
    if ($Codes -contains 1) { return 1 }
    if ($Codes -contains 2) { return 2 }
    if ($Codes -contains 3) { return 3 }
    return 0
}

if ($Layer -eq "arch") {
    $ArchManifest = Join-Path $env:LOCALAPPDATA "Winds\perf-fixtures\$ArchFixture\manifest.json"
    if (-not $SkipFixture -and -not (Test-Path $ArchManifest)) {
        # Temporary benchmark fixture: generated for this run, removed after it.
        & (Join-Path $PSScriptRoot "new-fixture.ps1") -Profile $ArchFixture
        if ($LASTEXITCODE -ne 0) {
            [Console]::Error.WriteLine("new-fixture.ps1 failed with exit code $LASTEXITCODE.")
            exit 1
        }
    }
    $Steps = '{"version":1,"steps":[{"type":"arch-scale","id":"perf-arch","outDir":"' + ($RunDir -replace "\\", "/") + '"}]}'
    [System.IO.File]::WriteAllText($StepsPath, $Steps, (New-Object System.Text.UTF8Encoding($false)))
    try {
        $ProbeArgs = @(
            (Join-Path $RepoRoot "tools\winds-probe\ui-smoke.mjs"),
            "--steps", $StepsPath,
            "--profile", $BuildProfile
        )
        if ($Json) { $ProbeArgs += "--json" }
        & node @ProbeArgs
        exit $LASTEXITCODE
    } finally {
        if (-not $SkipFixture) {
            # The over-scale fixture is temporary: it never outlives the run.
            & (Join-Path $PSScriptRoot "new-fixture.ps1") -Profile $ArchFixture -Remove | Out-Null
        }
    }
}

$StepType = if ($Layer -eq "regression") { "frame-timing" } else { "experience" }
$Steps = '{"version":1,"steps":[{"type":"' + $StepType + '","id":"perf-check","fixture":"' + $Scenario +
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
$ProbeExit = $LASTEXITCODE

if ($Layer -ne "regression") {
    exit $ProbeExit
}

$Traces = 1..$Runs | ForEach-Object { Join-Path $RunDir "run$_.json" }
$JudgeArgs = @(
    (Join-Path $RepoRoot "tools\perf\regression.mjs"),
    "judge",
    "--criterion", $Criterion,
    "--profile", $BuildProfile,
    "--fixture", $Scenario,
    "--traces", ($Traces -join ",")
)
if ($Json) { $JudgeArgs += "--json" }
& node @JudgeArgs
$RegressionExit = $LASTEXITCODE

exit (Worst-Exit @($ProbeExit, $RegressionExit))
