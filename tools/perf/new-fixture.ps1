# Deterministic fixture generator for Winds performance checks (ADR-0006).
#
# Fixtures live only under %LOCALAPPDATA%\Winds\perf-fixtures\<profile>\, never
# anywhere else. A fixture is a manifest.json describing every entry plus the
# real files and directories under .\data\. Same profile, count and seed on
# Windows PowerShell 5.1 always produce the same fixture.
#
# Profile typical-500: <Count> entries in one directory, 15% directories and
# 85% files, with a typical mix of ASCII and CJK names, extensions, sizes and
# timestamps. File bodies are never written and every non-empty file is marked
# sparse (FSCTL_SET_SPARSE) before its length is set, so sizes are metadata
# only. The script verifies that the volume's free space did not drop and
# removes the fixture otherwise: plain SetLength() would allocate real clusters.
#
# Profile arch: temporary over-scale fixture for the architecture layer of
# ADR-0006. It is exempt from the 500-entry default cap (real-machine benchmark
# exemption), must be generated right before the measurement and removed after
# it (new-fixture.ps1 -Profile arch -Remove); nothing else may keep it.
# The default count must match ARCH_TIERS.large.count in
# scripts/lib/perf-judge.mjs.
#
# ASCII only: PS 5.1 reads BOM-less scripts as ANSI (checked by scripts/ps1-ascii.mjs).
param(
    [string]$Profile = "typical-500",
    [int]$Count = 0,
    [int]$Seed = 20261222,
    [switch]$Force,
    [switch]$DryRun,
    [switch]$Remove
)

Set-StrictMode -Version 2.0
$ErrorActionPreference = "Stop"

# Fixtures stay at or below MAX_PAGE_SIZE (winds-core).
$MaxEntries = 500
# Temporary benchmark ceiling for the arch profile (ADR-0006 exemption).
$ArchMinEntries = 501
$ArchMaxEntries = 100000
# Must match ARCH_TIERS.large.count in scripts/lib/perf-judge.mjs.
$ArchDefaultCount = 10000
$ManifestFormat = 1
# Timestamps are spread over the two years ending at this fixed UTC date,
# so the fixture does not depend on the generation date.
$FixtureEpoch = [DateTime]::SpecifyKind([DateTime]::new(2026, 12, 22), [DateTimeKind]::Utc)
$MaxAgeMinutes = 730 * 24 * 60
# Free space may still move while the fixture is written (MFT growth, other
# processes); anything beyond this allowance means bodies were allocated.
$FreeSpaceAllowance = 256MB

function Write-Usage {
    Write-Output "Usage: new-fixture.ps1 [-Profile typical-500] [-Count 1..$MaxEntries] [-Seed <int>] [-Force] [-DryRun] [-Remove]"
    Write-Output "       new-fixture.ps1 -Profile arch [-Count $ArchMinEntries..$ArchMaxEntries] [-Seed <int>] [-Force] [-DryRun] [-Remove]"
}

if ($Profile -eq "arch") {
    if ($Count -eq 0) { $Count = $ArchDefaultCount }
} elseif ($Count -eq 0) {
    $Count = $MaxEntries
}

if ($Profile -ne "typical-500" -and $Profile -ne "arch") {
    Write-Error "Unknown profile '$Profile'. Only 'typical-500' and 'arch' are defined."
    Write-Usage
    exit 2
}
if ($Profile -eq "arch") {
    if ($Count -lt $ArchMinEntries -or $Count -gt $ArchMaxEntries) {
        Write-Error "-Count must be between $ArchMinEntries and $ArchMaxEntries for the arch profile (got $Count)."
        Write-Usage
        exit 2
    }
} else {
    if ($Count -lt 1 -or $Count -gt $MaxEntries) {
        Write-Error "-Count must be between 1 and $MaxEntries (got $Count)."
        Write-Usage
        exit 2
    }
}
if ([string]::IsNullOrEmpty($env:LOCALAPPDATA)) {
    Write-Error "LOCALAPPDATA is not set; fixtures must live under %LOCALAPPDATA%\Winds\perf-fixtures."
    exit 1
}

$FixturesRoot = Join-Path $env:LOCALAPPDATA "Winds\perf-fixtures"
$FixtureDir = Join-Path $FixturesRoot $Profile
$DataDir = Join-Path $FixtureDir "data"
$ManifestPath = Join-Path $FixtureDir "manifest.json"

# Name pools. CJK stems are built from code points to keep this file ASCII.
$AsciiWords = @(
    "report", "notes", "invoice", "design", "screenshot", "meeting", "draft", "archive",
    "backup", "build", "config", "data", "demo", "final", "image", "photo", "plan",
    "project", "readme", "source", "test", "video", "budget", "contract", "client",
    "release", "package", "assets", "docs", "tools", "scripts", "cache", "temp",
    "wireframe", "prototype", "summary", "timeline", "roadmap", "legacy", "export"
)
$CjkWords = @(
    (-join [char[]](0x62A5, 0x544A)),                 # report
    (-join [char[]](0x9884, 0x7B97)),                 # budget
    (-join [char[]](0x5408, 0x540C)),                 # contract
    (-join [char[]](0x8BBE, 0x8BA1, 0x7A3F)),         # design draft
    (-join [char[]](0x622A, 0x56FE)),                 # screenshot
    (-join [char[]](0x6570, 0x636E)),                 # data
    (-join [char[]](0x5907, 0x4EFD)),                 # backup
    (-join [char[]](0x9879, 0x76EE)),                 # project
    (-join [char[]](0x4F1A, 0x8BAE, 0x7EAA, 0x8981)), # meeting minutes
    (-join [char[]](0x65B9, 0x6848)),                 # proposal
    (-join [char[]](0x5BA2, 0x6237)),                 # client
    (-join [char[]](0x6458, 0x8981)),                 # summary
    (-join [char[]](0x7167, 0x7247))                  # photo
)
$SuffixWords = @("_draft", "_final", "_backup", "_copy", "_old", "_new")
# Extension and weight, for zero-byte, small and medium files.
$ExtensionTable = @(
    @(".txt", 8), @(".md", 6), @(".pdf", 8), @(".docx", 6), @(".xlsx", 6), @(".pptx", 4),
    @(".csv", 4), @(".json", 6), @(".log", 4), @(".xml", 2), @(".yml", 2), @(".toml", 2),
    @(".png", 10), @(".jpg", 10), @(".gif", 3), @(".svg", 3), @(".webp", 3), @(".ico", 1),
    @(".mp4", 5), @(".mov", 2), @(".mp3", 4), @(".wav", 2),
    @(".zip", 5), @(".7z", 2), @(".rar", 1), @(".tar.gz", 2),
    @(".rs", 5), @(".ts", 5), @(".js", 4), @(".py", 4), @(".html", 3), @(".css", 3),
    @(".sh", 2), @(".sql", 1), @(".exe", 2), @(".dll", 3), @(".msi", 1),
    @(".ttf", 1), @(".otf", 1), @(".bak", 2), @(".tmp", 1), @("", 2)
)
# Large files are mostly disk images, archives, media and binaries.
$LargeExtensions = @(".iso", ".zip", ".7z", ".rar", ".tar.gz", ".mp4", ".mov", ".dll", ".exe", ".msi", ".bak")
$TotalWeight = [double](($ExtensionTable | ForEach-Object { $_[1] } | Measure-Object -Sum).Sum)

function Get-Pick([System.Random]$Rng, [object[]]$Items) {
    return $Items[$Rng.Next(0, $Items.Length)]
}

function Get-Extension([System.Random]$Rng) {
    $roll = $Rng.NextDouble() * $TotalWeight
    $cumulative = 0.0
    foreach ($pair in $ExtensionTable) {
        $cumulative += [double]$pair[1]
        if ($roll -lt $cumulative) { return [string]$pair[0] }
    }
    return [string]$ExtensionTable[-1][0]
}

function New-Stem([System.Random]$Rng) {
    if ($Rng.NextDouble() -lt 0.05) {
        $parts = @()
        $n = $Rng.Next(3, 6)
        for ($i = 0; $i -lt $n; $i++) { $parts += (Get-Pick $Rng $AsciiWords) }
        return [string]($parts -join " ")
    }
    $words = $AsciiWords
    if ($Rng.NextDouble() -ge 0.7) { $words = $CjkWords }
    $stem = [string](Get-Pick $Rng $words)
    $roll = $Rng.NextDouble()
    if ($roll -lt 0.15) { $stem += " (" + $Rng.Next(2, 10) + ")" }
    elseif ($roll -lt 0.25) { $stem += "-v" + $Rng.Next(2, 6) }
    elseif ($roll -lt 0.40) { $stem += [string](Get-Pick $Rng $SuffixWords) }
    elseif ($roll -lt 0.50) { $stem += " " + $Rng.Next(1, 100) }
    return $stem
}

# Returns @{ Tier = "zero" | "small" | "medium" | "large"; Size = <long> }.
function New-Size([System.Random]$Rng) {
    $roll = $Rng.NextDouble()
    if ($roll -lt 0.05) { return @{ Tier = "zero"; Size = [long]0 } }
    $tier = $Rng.NextDouble()
    if ($tier -lt 0.60) { $lo = 1; $hi = 1MB; $name = "small" }
    elseif ($tier -lt 0.85) { $lo = 1MB; $hi = 64MB; $name = "medium" }
    else { $lo = 64MB; $hi = 512MB; $name = "large" }
    $size = [long][math]::Exp([math]::Log($lo) + $Rng.NextDouble() * ([math]::Log($hi) - [math]::Log($lo)))
    if ($size -lt $lo) { $size = [long]$lo }
    if ($size -gt $hi) { $size = [long]$hi }
    return @{ Tier = $name; Size = $size }
}

function New-MTime([System.Random]$Rng) {
    return $FixtureEpoch.AddMinutes(-$Rng.Next(0, $MaxAgeMinutes))
}

function Format-Utc([DateTime]$Time) {
    return $Time.ToString("yyyy-MM-ddTHH:mm:ssZ", [System.Globalization.CultureInfo]::InvariantCulture)
}

function Test-UnderRoot([string]$Path, [string]$Root) {
    $full = [System.IO.Path]::GetFullPath($Path)
    $base = [System.IO.Path]::GetFullPath($Root).TrimEnd("\") + "\"
    return $full.StartsWith($base, [System.StringComparison]::OrdinalIgnoreCase)
}

function Get-FreeBytes([string]$Path) {
    return (New-Object System.IO.DriveInfo([System.IO.Path]::GetPathRoot($Path))).AvailableFreeSpace
}

# Marks an open file sparse so that extending it allocates no clusters.
# Needs an NTFS or ReFS volume; the caller treats any failure as fatal rather
# than silently allocating real disk space.
function Set-Sparse([System.IO.FileStream]$Stream) {
    if (-not ("Winds.FixtureSparse" -as [type])) {
        Add-Type -TypeDefinition @"
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
namespace Winds {
    public static class FixtureSparse {
        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern bool DeviceIoControl(SafeFileHandle handle, uint controlCode,
            IntPtr inBuffer, uint inSize, IntPtr outBuffer, uint outSize, out uint returned, IntPtr overlapped);
        public static void Mark(SafeFileHandle handle) {
            uint returned;
            if (!DeviceIoControl(handle, 0x000900C4, IntPtr.Zero, 0, IntPtr.Zero, 0, out returned, IntPtr.Zero)) {
                throw new Win32Exception(Marshal.GetLastWin32Error());
            }
        }
    }
}
"@
    }
    [Winds.FixtureSparse]::Mark($Stream.SafeFileHandle)
}

# Plans every entry before touching the disk. Names are unique ignoring case,
# as Windows requires. `_mtime` is dropped again when the manifest is written.
function New-Plan([System.Random]$Rng) {
    $dirCount = [int][math]::Round($Count * 0.15)
    $seen = New-Object "System.Collections.Generic.HashSet[string]" ([System.StringComparer]::OrdinalIgnoreCase)
    $entries = New-Object System.Collections.ArrayList
    for ($i = 0; $i -lt $Count; $i++) {
        $isDir = $i -lt $dirCount
        $stem = New-Stem $Rng
        if ($isDir) {
            $sizeInfo = @{ Tier = "dir"; Size = [long]0 }
            $extension = ""
        } else {
            $sizeInfo = New-Size $Rng
            if ($sizeInfo.Tier -eq "large") { $extension = [string](Get-Pick $Rng $LargeExtensions) }
            else { $extension = Get-Extension $Rng }
        }
        $name = $stem + $extension
        $copy = 2
        while (-not $seen.Add($name)) {
            $name = $stem + " ($copy)" + $extension
            $copy++
        }
        $mtime = New-MTime $Rng
        [void]$entries.Add([ordered]@{
            name = $name
            kind = $(if ($isDir) { "dir" } else { "file" })
            size = $sizeInfo.Size
            mtimeUtc = (Format-Utc $mtime)
            _mtime = $mtime
        })
    }
    return $entries
}

function Write-Manifest($Entries) {
    # Directories first, then files, each sorted by name with an ordinal
    # comparison (culture-independent): the order a file manager shows by default.
    $public = New-Object System.Collections.ArrayList
    foreach ($kind in @("dir", "file")) {
        $byName = @{}
        $names = New-Object System.Collections.ArrayList
        foreach ($entry in $Entries) {
            if ($entry.kind -ne $kind) { continue }
            $byName[$entry.name] = $entry
            [void]$names.Add($entry.name)
        }
        $sorted = [string[]]$names.ToArray()
        [System.Array]::Sort($sorted, [System.StringComparer]::Ordinal)
        foreach ($name in $sorted) {
            $entry = $byName[$name]
            [void]$public.Add([ordered]@{
                name = $entry.name
                kind = $entry.kind
                size = $entry.size
                mtimeUtc = $entry.mtimeUtc
            })
        }
    }
    $manifest = [ordered]@{
        format = $ManifestFormat
        profile = $Profile
        generator = "tools/perf/new-fixture.ps1"
        seed = $Seed
        count = $Count
        generatedAtUtc = (Format-Utc ([DateTime]::UtcNow))
        entries = @($public)
    }
    $json = ConvertTo-Json -InputObject $manifest -Depth 4
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($ManifestPath, $json + "`n", $utf8)
}

if ($Remove) {
    if (-not (Test-Path -LiteralPath $FixtureDir)) {
        Write-Output "No fixture to remove: $FixtureDir"
        exit 0
    }
    if (-not (Test-UnderRoot $FixtureDir $FixturesRoot)) {
        Write-Error "Refusing to remove '$FixtureDir': outside $FixturesRoot."
        exit 1
    }
    if ($DryRun) {
        Write-Output "Dry run: would remove $FixtureDir"
        exit 0
    }
    Remove-Item -LiteralPath $FixtureDir -Recurse -Force
    Write-Output "Removed fixture ${Profile}: $FixtureDir"
    exit 0
}

$existing = $null
if (Test-Path -LiteralPath $ManifestPath) {
    try {
        $existing = Get-Content -LiteralPath $ManifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
    } catch {
        $existing = $null
    }
}
$upToDate = $false
if ($null -ne $existing) {
    try {
        $upToDate = ($existing.format -eq $ManifestFormat -and $existing.profile -eq $Profile -and
            $existing.count -eq $Count -and $existing.seed -eq $Seed -and (Test-Path -LiteralPath $DataDir))
    } catch {
        # An unreadable or older manifest is regenerated.
        $upToDate = $false
    }
}
if ($upToDate -and -not $Force) {
    Write-Output "Fixture $Profile is up to date: $FixtureDir ($Count entries). Use -Force to regenerate."
    exit 0
}

$rng = New-Object System.Random($Seed)
$plan = New-Plan $rng

if ($DryRun) {
    $dirs = @($plan | Where-Object { $_.kind -eq "dir" }).Count
    $bytes = ($plan | Where-Object { $_.kind -eq "file" } | ForEach-Object { $_.size } | Measure-Object -Sum).Sum
    Write-Output "Dry run: $FixtureDir"
    Write-Output ("  entries={0} dirs={1} files={2} logicalBytes={3}" -f $plan.Count, $dirs, ($plan.Count - $dirs), $bytes)
    Write-Output ("  existing fixture would be replaced: {0}" -f (Test-Path -LiteralPath $FixtureDir))
    exit 0
}

if (Test-Path -LiteralPath $FixtureDir) {
    if (-not (Test-UnderRoot $FixtureDir $FixturesRoot)) {
        Write-Error "Refusing to remove '$FixtureDir': outside $FixturesRoot."
        exit 1
    }
    Remove-Item -LiteralPath $FixtureDir -Recurse -Force
}
[void](New-Item -ItemType Directory -Path $DataDir -Force)
$freeBefore = Get-FreeBytes $FixtureDir

foreach ($entry in $plan) {
    $path = Join-Path $DataDir $entry.name
    if ($entry.kind -eq "dir") {
        [void](New-Item -ItemType Directory -Path $path)
        [System.IO.Directory]::SetLastWriteTimeUtc($path, $entry._mtime)
        [System.IO.Directory]::SetCreationTimeUtc($path, $entry._mtime)
    } else {
        $stream = [System.IO.File]::Open($path, [System.IO.FileMode]::CreateNew, [System.IO.FileAccess]::Write, [System.IO.FileShare]::None)
        try {
            if ($entry.size -gt 0) {
                Set-Sparse $stream
                $stream.SetLength($entry.size)
            }
        } finally {
            $stream.Dispose()
        }
        [System.IO.File]::SetLastWriteTimeUtc($path, $entry._mtime)
        [System.IO.File]::SetCreationTimeUtc($path, $entry._mtime)
    }
}
Write-Manifest $plan

$freeAfter = Get-FreeBytes $FixtureDir
if ($freeAfter -lt ($freeBefore - $FreeSpaceAllowance)) {
    Remove-Item -LiteralPath $FixtureDir -Recurse -Force
    Write-Error ("Fixture {0} allocated real disk space ({1:N0} bytes); sparse files are not supported on this volume. Fixture removed." -f $Profile, ($freeBefore - $freeAfter))
    exit 1
}

$onDisk = @(Get-ChildItem -LiteralPath $DataDir -Force).Count
if ($onDisk -ne $plan.Count) {
    Write-Error "Fixture $Profile is incomplete: manifest lists $($plan.Count) entries but data\ holds $onDisk."
    exit 1
}
$dirTotal = @($plan | Where-Object { $_.kind -eq "dir" }).Count
$fileTotal = $plan.Count - $dirTotal
$logicalBytes = ($plan | Where-Object { $_.kind -eq "file" } | ForEach-Object { $_.size } | Measure-Object -Sum).Sum
Write-Output ("Fixture {0} written: {1}" -f $Profile, $FixtureDir)
Write-Output ("  entries={0} dirs={1} files={2} logicalBytes={3} seed={4}" -f $plan.Count, $dirTotal, $fileTotal, $logicalBytes, $Seed)
exit 0
