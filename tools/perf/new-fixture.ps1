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
# Profiles boundary-*: deterministic boundary-family fixtures (WND-39) for
# functional walk-throughs and probes. They are never measured against the
# ADR-0006 criteria and stay at or below the 500-entry cap. Their plans are
# fixed by construction: -Count and -Seed are not accepted.
# boundary-reserved: Windows reserved device names (CON, PRN, AUX, NUL,
#   COM1-9, LPT1-9) plus suffixed and case variants, created through the \\?\
#   verbatim prefix because plain Win32 paths resolve them to devices.
# boundary-deep: a depth-128 directory chain with a 244-character file name,
#   so absolute paths exceed MAX_PATH and require the \\?\ prefix. Nested
#   entries carry a relative path (backslash separators) in the name field.
# boundary-unicode: NFC and NFD forms of the same visual name, surrogate-pair
#   CJK and emoji names, plus leading-space, trailing-space and trailing-dot
#   names that plain Win32 path normalization trims away.
# boundary-content: small real text bodies (UTF-8, UTF-8 BOM, UTF-16 LE,
#   CRLF/LF, markdown) for quick-look preview scenarios; the only profile
#   that writes file bodies.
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
# Boundary profiles have fixed deterministic plans; -Count and -Seed are not
# accepted for them.
$BoundaryProfiles = @("boundary-reserved", "boundary-deep", "boundary-unicode", "boundary-content")
$BoundaryPlanCounts = @{
    "boundary-reserved" = 27
    "boundary-deep"     = 132
    "boundary-unicode"  = 9
    "boundary-content"  = 11
}
# Control directory name for the reserved profile, built from code points to
# keep this file ASCII.
$SampleDirName = -join [char[]](0x6837, 0x4F8B)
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
    Write-Output "       new-fixture.ps1 -Profile boundary-reserved|boundary-deep|boundary-unicode|boundary-content [-Force] [-DryRun] [-Remove]"
}

if ($Profile -ne "typical-500" -and $Profile -ne "arch" -and $BoundaryProfiles -notcontains $Profile) {
    Write-Error "Unknown profile '$Profile'. Only 'typical-500', 'arch' and the boundary-* profiles are defined."
    Write-Usage
    exit 2
}
if ($Count -ne 0 -and $BoundaryProfiles -contains $Profile) {
    Write-Error "Profile '$Profile' has a fixed deterministic plan; -Count is not accepted (got $Count)."
    Write-Usage
    exit 2
}
if ($Profile -eq "arch") {
    if ($Count -eq 0) { $Count = $ArchDefaultCount }
} elseif ($BoundaryProfiles -contains $Profile) {
    $Count = $BoundaryPlanCounts[$Profile]
} elseif ($Count -eq 0) {
    $Count = $MaxEntries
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

# Creates empty files and directories through the \\?\ verbatim prefix, for
# names plain Win32 paths cannot address (reserved device names, trailing
# dots and spaces) or cannot reach (paths beyond MAX_PATH).
function Use-LongPathType {
    if (-not ("Winds.FixtureLongPath" -as [type])) {
        Add-Type -TypeDefinition @"
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
namespace Winds {
    public static class FixtureLongPath {
        [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
        private static extern SafeFileHandle CreateFileW(string name, uint access, uint share,
            IntPtr security, uint disposition, uint flags, IntPtr template);
        [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
        private static extern bool CreateDirectoryW(string name, IntPtr security);
        [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
        private static extern uint GetFileAttributesW(string name);
        public static void CreateFile(string extendedPath) {
            // GENERIC_WRITE with CREATE_NEW: the same never-overwrite rule as
            // FileMode.CreateNew in the plain path branch.
            SafeFileHandle handle = CreateFileW(extendedPath, 0x40000000u, 0, IntPtr.Zero, 1u, 0u, IntPtr.Zero);
            if (handle.IsInvalid) {
                throw new Win32Exception(Marshal.GetLastWin32Error());
            }
            handle.Dispose();
        }
        public static void CreateDirectory(string extendedPath) {
            if (!CreateDirectoryW(extendedPath, IntPtr.Zero)) {
                throw new Win32Exception(Marshal.GetLastWin32Error());
            }
        }
        // Test-Path in PS 5.1 mishandles verbatim paths; attributes queries
        // are the reliable existence probe.
        public static bool Exists(string extendedPath) {
            return GetFileAttributesW(extendedPath) != 0xFFFFFFFFu;
        }
        public static bool IsDirectory(string extendedPath) {
            uint attributes = GetFileAttributesW(extendedPath);
            return attributes != 0xFFFFFFFFu && (attributes & 0x10u) != 0;
        }
    }
}
"@
    }
}

# Removes a fixture tree. Plain Remove-Item fails on verbatim-created names
# (reserved device names, trailing dots and spaces); falling back to a \\?\-
# prefixed recursive delete keeps -Remove working for every profile.
function Remove-FixtureTree([string]$Path) {
    try {
        Remove-Item -LiteralPath $Path -Recurse -Force -ErrorAction Stop
    } catch {
        [System.IO.Directory]::Delete(("\\?\" + [System.IO.Path]::GetFullPath($Path)), $true)
    }
}

# Boundary plan entries are fixed by construction: fixed epoch mtime, no
# randomness. Internal fields (_mtime, _extended, _body, _encoding) drive the
# creation loop and are dropped when the manifest is written.
function New-BoundaryEntry([string]$Name, [string]$Kind, [bool]$Extended, [long]$Size, $Body, $BodyEncoding) {
    return [ordered]@{
        name = $Name
        kind = $Kind
        size = $Size
        mtimeUtc = (Format-Utc $FixtureEpoch)
        _mtime = $FixtureEpoch
        _extended = $Extended
        _body = $Body
        _encoding = $BodyEncoding
    }
}

function New-ReservedPlan {
    $entries = New-Object System.Collections.ArrayList
    # Reserved device names cannot be created through plain Win32 paths: the
    # final component would resolve to the device itself.
    foreach ($base in @("CON", "PRN", "AUX", "NUL")) {
        [void]$entries.Add((New-BoundaryEntry $base "file" $true 0 $null $null))
    }
    foreach ($i in 1..9) {
        [void]$entries.Add((New-BoundaryEntry ("COM" + $i) "file" $true 0 $null $null))
        [void]$entries.Add((New-BoundaryEntry ("LPT" + $i) "file" $true 0 $null $null))
    }
    foreach ($name in @("CON.txt", "NUL.txt", "com1.txt")) {
        [void]$entries.Add((New-BoundaryEntry $name "file" $true 0 $null $null))
    }
    # Plain control entries prove the directory itself is listable.
    [void]$entries.Add((New-BoundaryEntry "plain.txt" "file" $false 0 $null $null))
    [void]$entries.Add((New-BoundaryEntry $SampleDirName "dir" $false 0 $null $null))
    return $entries
}

function New-DeepPlan {
    $entries = New-Object System.Collections.ArrayList
    $depth = 128
    $segments = New-Object System.Collections.ArrayList
    for ($i = 0; $i -lt $depth; $i++) {
        [void]$segments.Add("level" + $i.ToString("000"))
        [void]$entries.Add((New-BoundaryEntry ($segments -join "\") "dir" $true 0 $null $null))
    }
    $deepest = $segments -join "\"
    [void]$entries.Add((New-BoundaryEntry ($deepest + "\deep.txt") "file" $true 0 $null $null))
    # A 244-character single component: NTFS allows up to 255, plain Win32
    # paths fail long before that, the verbatim prefix carries it.
    $longName = ("a" * 240) + ".txt"
    [void]$entries.Add((New-BoundaryEntry ($deepest + "\" + $longName) "file" $true 0 $null $null))
    $mid10 = (@($segments[0..9]) -join "\") + "\note.txt"
    $mid30 = (@($segments[0..29]) -join "\") + "\note.txt"
    [void]$entries.Add((New-BoundaryEntry $mid10 "file" $true 0 $null $null))
    [void]$entries.Add((New-BoundaryEntry $mid30 "file" $true 0 $null $null))
    return $entries
}

function New-UnicodePlan {
    $entries = New-Object System.Collections.ArrayList
    # NFC and NFD forms of the same visual name: byte-different, so both can
    # coexist and only differ in normalization.
    $nfc = "caf" + [string][char]0x00E9 + ".txt"
    $nfd = "caf" + [string][char]0x0065 + [string][char]0x0301 + ".txt"
    [void]$entries.Add((New-BoundaryEntry $nfc "file" $false 0 $null $null))
    [void]$entries.Add((New-BoundaryEntry $nfd "file" $false 0 $null $null))
    # Surrogate-pair names: an astral CJK ideograph (U+20000) and emoji
    # (U+1F600, U+1F601 as a directory).
    $extB = -join [char[]](0xD840, 0xDC00)
    $emoji = -join [char[]](0xD83D, 0xDE00)
    $emojiDir = -join [char[]](0xD83D, 0xDE01)
    [void]$entries.Add((New-BoundaryEntry ($extB + ".txt") "file" $false 0 $null $null))
    [void]$entries.Add((New-BoundaryEntry ($emoji + ".txt") "file" $false 0 $null $null))
    [void]$entries.Add((New-BoundaryEntry $emojiDir "dir" $false 0 $null $null))
    # Leading space, trailing space and trailing dots: plain Win32 path
    # normalization trims them away, so they need the verbatim prefix.
    [void]$entries.Add((New-BoundaryEntry " head.txt" "file" $true 0 $null $null))
    [void]$entries.Add((New-BoundaryEntry "tail.txt " "file" $true 0 $null $null))
    [void]$entries.Add((New-BoundaryEntry "dot.txt." "file" $true 0 $null $null))
    [void]$entries.Add((New-BoundaryEntry "dots.txt.." "file" $true 0 $null $null))
    return $entries
}

function New-ContentPlan {
    $entries = New-Object System.Collections.ArrayList
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    $utf8Bom = New-Object System.Text.UTF8Encoding($true)
    $utf16 = [System.Text.Encoding]::Unicode
    $cjk = -join [char[]](0x6587, 0x6863, 0x6458, 0x8981)
    $emoji = -join [char[]](0xD83D, 0xDE00)
    $readme = "# Boundary content fixture`r`n`r`nPreview targets for the quick-look scenario.`r`n`r`n- plain UTF-8 text`r`n- markdown headings and lists`r`n`r`n" + $cjk + " paragraph.`r`n"
    $table = "# Table sample`r`n`r`n| name | value |`r`n| --- | --- |`r`n| alpha | 1 |`r`n| beta | 2 |`r`n| gamma | 3 |`r`n"
    $notes = "Meeting notes (boundary fixture).`r`nLine two.`r`n" + $cjk + " line.`r`n"
    $unicode = "emoji: " + $emoji + " cjk: " + $cjk + "`r`n"
    $log = ""
    foreach ($i in 1..5) {
        $log += "[2026-12-22T00:00:0" + ($i - 1) + "Z] boundary fixture log line " + $i + "`r`n"
    }
    $paddingLine = "boundary content padding line " + ("x" * 103) + "`r`n"
    $large = $paddingLine * 512
    # An ArrayList of triples: a plain array of inner arrays would be
    # flattened by PowerShell and lose the grouping.
    $spec = New-Object System.Collections.ArrayList
    [void]$spec.Add(@("readme.md", $readme, $utf8))
    [void]$spec.Add(@("table.md", $table, $utf8))
    [void]$spec.Add(@("notes.txt", $notes, $utf8))
    [void]$spec.Add(@("unicode.txt", $unicode, $utf8))
    [void]$spec.Add(@("bom-utf8.txt", "BOM prefix sample.`r`n", $utf8Bom))
    # Parenthesize concatenations inside array literals: PS 5.1 splits
    # "a" + $b into separate elements there.
    [void]$spec.Add(@("utf16.txt", ("UTF-16 LE sample with CJK: " + $cjk + "`r`n"), $utf16))
    [void]$spec.Add(@("crlf-only.txt", "`r`n`r`n`r`n", $utf8))
    [void]$spec.Add(@("no-final-newline.txt", "no trailing newline", $utf8))
    [void]$spec.Add(@("empty.txt", "", $utf8))
    [void]$spec.Add(@("small.log", $log, $utf8))
    [void]$spec.Add(@("large.txt", $large, $utf8))
    foreach ($item in $spec) {
        # A cast inside the command argument list swallows the following
        # arguments in PS 5.1, so the body text is cast on its own line.
        $body = [string]$item[1]
        $size = [long]$item[2].GetByteCount($body)
        [void]$entries.Add((New-BoundaryEntry $item[0] "file" $false $size $body $item[2]))
    }
    return $entries
}

# Plans every entry before touching the disk. Names are unique ignoring case,
# as Windows requires. `_mtime` is dropped again when the manifest is written.
function New-Plan([System.Random]$Rng) {
    if ($Profile -eq "boundary-reserved") { return New-ReservedPlan }
    if ($Profile -eq "boundary-deep") { return New-DeepPlan }
    if ($Profile -eq "boundary-unicode") { return New-UnicodePlan }
    if ($Profile -eq "boundary-content") { return New-ContentPlan }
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
    Remove-FixtureTree $FixtureDir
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
    Remove-FixtureTree $FixtureDir
}
[void](New-Item -ItemType Directory -Path $DataDir -Force)
$freeBefore = Get-FreeBytes $FixtureDir

if ($BoundaryProfiles -contains $Profile) {
    Use-LongPathType
}

foreach ($entry in $plan) {
    $path = Join-Path $DataDir $entry.name
    $timePath = $path
    if ($entry.kind -eq "dir") {
        if ($entry._extended) {
            $timePath = "\\?\" + $path
            [Winds.FixtureLongPath]::CreateDirectory($timePath)
        } else {
            [void](New-Item -ItemType Directory -Path $path)
        }
        [System.IO.Directory]::SetLastWriteTimeUtc($timePath, $entry._mtime)
        [System.IO.Directory]::SetCreationTimeUtc($timePath, $entry._mtime)
    } else {
        if ($null -ne $entry._body) {
            # Real bodies (boundary-content only): never sparse, the preview
            # scenarios read the actual bytes.
            [System.IO.File]::WriteAllText($path, [string]$entry._body, $entry._encoding)
        } elseif ($entry._extended) {
            $timePath = "\\?\" + $path
            [Winds.FixtureLongPath]::CreateFile($timePath)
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
        }
        [System.IO.File]::SetLastWriteTimeUtc($timePath, $entry._mtime)
        [System.IO.File]::SetCreationTimeUtc($timePath, $entry._mtime)
    }
}
Write-Manifest $plan

$freeAfter = Get-FreeBytes $FixtureDir
if ($freeAfter -lt ($freeBefore - $FreeSpaceAllowance)) {
    Remove-FixtureTree $FixtureDir
    Write-Error ("Fixture {0} allocated real disk space ({1:N0} bytes); sparse files are not supported on this volume. Fixture removed." -f $Profile, ($freeBefore - $freeAfter))
    exit 1
}

# Verify every planned entry on disk through the verbatim prefix, so nested
# and verbatim-created names are covered too.
Use-LongPathType
foreach ($entry in $plan) {
    $probe = "\\?\" + (Join-Path $DataDir $entry.name)
    if ($entry.kind -eq "dir") {
        if (-not [Winds.FixtureLongPath]::IsDirectory($probe)) {
            Write-Error "Fixture $Profile is incomplete: planned directory '$($entry.name)' is missing on disk."
            exit 1
        }
    } else {
        if (-not [Winds.FixtureLongPath]::Exists($probe)) {
            Write-Error "Fixture $Profile is incomplete: planned file '$($entry.name)' is missing on disk."
            exit 1
        }
    }
}
$dirTotal = @($plan | Where-Object { $_.kind -eq "dir" }).Count
$fileTotal = $plan.Count - $dirTotal
$logicalBytes = ($plan | Where-Object { $_.kind -eq "file" } | ForEach-Object { $_.size } | Measure-Object -Sum).Sum
Write-Output ("Fixture {0} written: {1}" -f $Profile, $FixtureDir)
Write-Output ("  entries={0} dirs={1} files={2} logicalBytes={3} seed={4}" -f $plan.Count, $dirTotal, $fileTotal, $logicalBytes, $Seed)
exit 0
