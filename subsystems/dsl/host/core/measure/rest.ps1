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

# The kernel's memory is in sections, so it counts as shared though one program alone has it all: what the
# others hold of it is there once.
function Get-Held {
    $all = @(Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter "Name LIKE 'dsl-%'")
    $sum = { param($them, $what) [math]::Round(($them | Measure-Object $what -Sum).Sum / 1MB, 1) }
    $kernel = @($all | Where-Object Name -Like 'dsl-kernel*')
    $guests = @($all | Where-Object Name -Like 'dsl-process*')
    $rest = @($all | Where-Object { $_.Name -notlike 'dsl-kernel*' -and $_.Name -notlike 'dsl-process*' })
    # What of the kernel's process is in memory right now, by kind: its own, in sections, and of files.
    (Get-Process dsl-kernel | ForEach-Object {
            "the kernel's process: in memory {0:n1}, its own {1:n1}, promised {2:n1}, handles {3}, threads {4}" -f ($_.WorkingSet64 / 1MB),
            ((Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter "IDProcess = $($_.Id)").WorkingSetPrivate / 1MB), ($_.PrivateMemorySize64 / 1MB), $_.HandleCount, $_.Threads.Count }) | Out-Host
    $pages = try {
        $them = Get-Counter '\Hyper-V Hypervisor Root Partition(*)\Deposited Pages' -ErrorAction Stop
        [math]::Round(($them.CounterSamples | Measure-Object CookedValue -Sum).Sum * 4096 / 1MB, 1)
    } catch { '' }
    (& $sum $kernel WorkingSet), $guests.Count, (& $sum $guests WorkingSetPrivate), (& $sum $rest WorkingSetPrivate),
    (& $sum $all PoolNonpagedBytes), (& $sum $all PrivateBytes), $pages
}

& $dsl --state $State install --image $Image $Id 2>&1 | Out-Host
if ($LASTEXITCODE -ne 0) { throw "it was not installed: $LASTEXITCODE" }
$steps = 'kernel', 'pieces', 'files', 'soon', 'touched', 'processors'
$turns = @('') + @(0..$steps.Count | ForEach-Object { ($steps | Select-Object -First $_) -join ',' }) + @('')
[IO.File]::WriteAllText($file, '')
$env:DSX_REST_STEPS = "@$file"
$table = [System.Collections.Generic.List[string]]::new()
$table.Add(('steps', 'first shell after the rest before, ms', 'the next one, ms', "the kernel's process, MiB", 'guest processes',
        'their own, MiB', "DSL's other programs, MiB", 'nonpaged pool, MiB', 'promised, MiB', 'hypervisor, MiB') -join "`t")
try {
    foreach ($turn in $turns) {
        [IO.File]::WriteAllText($file, $turn)
        $first, $next = (Measure-Shell), (Measure-Shell)
        Start-Sleep -Seconds $Rest
        $name = if ($turn) { $turn } else { 'none' }
        $table.Add((@($name, $first, $next) + @(Get-Held)) -join "`t")
        $table[-1] | Out-Host
    }
} finally {
    & $dsl --state $State stop --all 2>&1 | Out-Host
    Remove-Item Env:DSX_REST_STEPS
    Get-ChildItem $State -Recurse -Filter '*.log*' -ErrorAction Ignore |
        Select-String -Pattern '^rest steps:', '^memory: ' | Select-Object -Last 150 | ForEach-Object { $_.Line } | Out-Host
}
$log = Get-ChildItem $State -Recurse -Filter '*.log*' -ErrorAction Ignore | Select-String -Pattern '^rest steps:.*cannot be read'
if ($log) { throw "the steps were not read, so nothing was measured: $($log[0].Line)" }
"== the table"
$table
