# What a distribution holds of the host's memory while nobody uses it, with each of the steps by which a
# guest lets go of it at rest (dsx/process/rest_steps.rs), one after another in one start. Nothing else of
# DSL runs on the computer meanwhile.
#
#   pwsh rest.ps1 -Programs <folder of dsl.exe> -State <a folder for this alone> -Image <file> -Id ubuntu-24.04
#
# Each line is a state after a minute and a half without a shell. The first turn only warms up, and the last
# is the first step again: what differs between those two is not the steps'. One table, with tabs between.
param(
    [Parameter(Mandatory)][string]$Programs,
    [Parameter(Mandatory)][string]$State,
    [Parameter(Mandatory)][string]$Image,
    [string]$Id = 'ubuntu-24.04',
    [int]$Rest = 90
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/host_memory.ps1"
$dsl = Join-Path $Programs 'dsl.exe'
New-Item -ItemType Directory -Force $State | Out-Null
# The kernel's process is in a container that may read what everybody and every container may, so the file is in a
# folder of its own with these rights.
$told = (New-Item -ItemType Directory -Force "$State-told").FullName
icacls $told /grant '*S-1-1-0:(OI)(CI)(RX)' '*S-1-15-2-1:(OI)(CI)(RX)' '*S-1-15-2-2:(OI)(CI)(RX)' | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'nobody else can be let read the steps' }
$file = Join-Path $told 'steps.txt'

# How long a command in a new shell takes, in milliseconds.
function Measure-Shell {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    & $dsl --state $State shell -d $Id -u root -- true 2>&1 | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "a shell ended with $LASTEXITCODE" }
    $watch.ElapsedMilliseconds
}

Add-Type -TypeDefinition @'
using System; using System.Collections.Generic; using System.Runtime.InteropServices; using System.Text;
public static class InMemory {
    [StructLayout(LayoutKind.Sequential)] struct Region { public ulong At, Whole; public uint First, Pad; public ulong Length; public uint State, Protect, Kind, Pad2; }
    [DllImport("kernel32")] static extern IntPtr OpenProcess(uint access, bool inherit, int id);
    [DllImport("kernel32")] static extern bool CloseHandle(IntPtr handle);
    [DllImport("kernel32")] static extern UIntPtr VirtualQueryEx(IntPtr of, ulong at, out Region region, UIntPtr length);
    [DllImport("psapi")] static extern bool QueryWorkingSetEx(IntPtr of, [In, Out] ulong[] pages, uint length);
    [DllImport("psapi", CharSet = CharSet.Unicode)] static extern uint GetMappedFileNameW(IntPtr of, ulong at, StringBuilder name, uint length);
    // KiB in memory for each kind of memory: private, a section without a file, or the file's name.
    public static SortedDictionary<string, long> Of(int id) {
        var held = new SortedDictionary<string, long>();
        var of = OpenProcess(0x410, false, id);
        if (of == IntPtr.Zero) { throw new System.ComponentModel.Win32Exception(); }
        Region region; ulong at = 0;
        while (VirtualQueryEx(of, at, out region, (UIntPtr)48) != UIntPtr.Zero) {
            if (region.State == 0x1000) {
                long here = 0;
                for (ulong from = 0; from < region.Length; from += 4096UL * 4096) {
                    ulong many = Math.Min(4096, (region.Length - from) / 4096);
                    var pages = new ulong[many * 2];
                    for (ulong each = 0; each < many; each++) { pages[each * 2] = region.At + from + each * 4096; }
                    if (!QueryWorkingSetEx(of, pages, (uint)(many * 16))) { throw new System.ComponentModel.Win32Exception(); }
                    for (ulong each = 0; each < many; each++) { here += (long)(pages[each * 2 + 1] & 1); }
                }
                if (here != 0) {
                    string kind = "private";
                    if (region.Kind != 0x20000) {
                        var name = new StringBuilder(600);
                        kind = GetMappedFileNameW(of, region.At, name, 600) != 0 ? System.IO.Path.GetFileName(name.ToString()) : "sections without a file";
                    }
                    long before; held.TryGetValue(kind, out before); held[kind] = before + here * 4;
                }
            }
            ulong next = region.At + region.Length;
            if (next <= at) { break; }
            at = next;
        }
        CloseHandle(of);
        return held;
    }
}
'@

# What the kernel's processes have in memory, by kind.
function Show-Kernels {
    foreach ($process in Get-Process dsl-kernel) {
        $held = [InMemory]::Of($process.Id)
        $most = $held.GetEnumerator() | Sort-Object Value -Descending | Select-Object -First 12
        "in memory of kernel $($process.Id), KiB: " + (($most | ForEach-Object { "$($_.Key) $($_.Value)" }) -join ', ') | Out-Host
    }
}

# How long the kernel's program takes to start, say how it is used and end: what its libraries cost.
$kernel = Join-Path $Programs 'dsl-kernel.exe'
$starts = foreach ($turn in 1..21) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    & $kernel 2>&1 | Out-Null
    $watch.Elapsed.TotalMilliseconds
}
"the kernel's program starts and ends in $([math]::Round(($starts | Sort-Object)[10], 1)) ms (the median of 21)" | Out-Host

Start-Sleep -Seconds 30
$before, $null = Get-InUse
"in use before any DSL, MiB: $before; the hypervisor's partitions: $(Get-Partitions)" | Out-Host
# The kernel's memory is in sections, so it counts as shared though one program alone has it all: what the
# others hold of it is there once.
function Get-Held {
    $all = @(Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter "Name LIKE 'dsl-%'")
    $sum = { param($them, $what) [math]::Round(($them | Measure-Object $what -Sum).Sum / 1MB, 1) }
    $kernel = @($all | Where-Object Name -Like 'dsl-kernel*')
    $guests = @($all | Where-Object Name -Like 'dsl-process*')
    $rest = @($all | Where-Object { $_.Name -notlike 'dsl-kernel*' -and $_.Name -notlike 'dsl-process*' })
    $used, $waits = Get-InUse
    (& $sum $kernel WorkingSet), $guests.Count, (& $sum $guests WorkingSetPrivate), (& $sum $rest WorkingSetPrivate),
    (& $sum $all PoolNonpagedBytes), (& $sum $all PrivateBytes), [math]::Round($used - $before, 1), $waits, (Get-Partitions)
}

& $dsl --state $State install --image $Image $Id 2>&1 | Out-Host
if ($LASTEXITCODE -ne 0) { throw "it was not installed: $LASTEXITCODE" }
$steps = 'kernel', 'pieces', 'files', 'soon', 'touched', 'processors'
$turns = '', 'kernel', ($steps -join ','), ''
[IO.File]::WriteAllText($file, '')
$env:DSX_REST_STEPS = "@$file"
$table = [System.Collections.Generic.List[string]]::new()
$table.Add(('steps', 'first shell after the rest before, ms', 'the next one, ms', "the kernel's process, MiB", 'guest processes',
        'their own, MiB', "DSL's other programs, MiB", 'nonpaged pool, MiB', 'promised, MiB',
        'in use on the computer more than before, MiB', 'of all in use waits to be written, MiB', "the hypervisor's partitions, MiB") -join "`t")
try {
    foreach ($turn in $turns) {
        [IO.File]::WriteAllText($file, $turn)
        $first, $next = (Measure-Shell), (Measure-Shell)
        Start-Sleep -Seconds $Rest
        $name = if ($turn) { $turn } else { 'none' }
        $table.Add((@($name, $first, $next) + @(Get-Held)) -join "`t")
        $table[-1] | Out-Host
        Show-Kernels
    }
    Show-Partitions
} finally {
    & $dsl --state $State stop --all 2>&1 | Out-Host
    Remove-Item Env:DSX_REST_STEPS
    "in use after DSL ended, MiB: $((Get-InUse)[0]); the hypervisor's partitions: $(Get-Partitions)" | Out-Host
    Get-ChildItem $State -Recurse -Filter '*.log*' -ErrorAction Ignore |
        Select-String -Pattern '^rest steps:', '^memory: ' | Select-Object -Last 150 | ForEach-Object { $_.Line } | Out-Host
}
$log = Get-ChildItem $State -Recurse -Filter '*.log*' -ErrorAction Ignore | Select-String -Pattern '^rest steps:.*cannot be read'
if ($log) { throw "the steps were not read, so nothing was measured: $($log[0].Line)" }
"== the table"
$table
