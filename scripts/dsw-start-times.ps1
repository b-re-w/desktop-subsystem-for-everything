# Measures how long a start of DSW takes on this PC, and where the time goes: once with all processors and once with one.
#
#   pwsh scripts/dsw-start-times.ps1 -Programs <folder with dsw.exe> [-Out <file>]
#
# Each of the two runs has a new folder of its own, with a new guest in it. The DSW that you use, its disk and its guest are
# not touched, and may even run meanwhile, but then the times say less. A window of Notepad and one of Character Map open
# twice, and the PC is busy for some minutes.
#
# What it writes is one text file: times, counts, and the numbers of events. No names of files, users or computers are in it.
# It deletes nothing. The folder of the two runs is named at the end: remove it yourself when you have the file.
param(
    [Parameter(Mandatory)] [string] $Programs,
    [string] $Out = (Join-Path (Get-Location) 'dsw-start-times.txt'),
    # How long one program may take to open, the guest's first start among it.
    [int] $Minutes = 20
)
$ErrorActionPreference = 'Stop'

$Programs = (Resolve-Path $Programs).Path
$dsw = Join-Path $Programs 'dsw.exe'
$kernel = Join-Path $Programs 'dsw-kernel.exe'
foreach ($program in $dsw, $kernel) {
    if (-not (Test-Path $program)) { throw "there is no $program" }
}
# A program that was built without its drivers starts a guest that has no disk.
$held = @(& $kernel --holds)
foreach ($part in 'dswdisk.sys', 'dswscreen.sys', 'dswinput.sys', 'dswservice.exe', 'dswagent.exe') {
    if (-not ($held -match "^$([regex]::Escape($part)) \d+ ")) {
        throw "dsw-kernel.exe was built without $part, and no app can be opened with it"
    }
}

# The lines of the guest's log that are taken. None of them has a name or a path in it.
$wanted = @(
    '^\[\d', '^it was ready after', '^  (reading|the rest)', '^the disk: ready after', '^the disk was read', '^and written ',
    '^the guest went on meanwhile', '^the host took', '^they waited ', '^its processors ', '^\d+ pieces of memory',
    '^\d+ pictures of', '^the hypervisor saw to: ', '^left (to ask|for a register)', '^the guest starts again',
    '^the guest did not end'
) -join '|'
# The guest's own records that say when a part of a start was done, by their numbers alone.
$providers = 'Kernel-General', 'Kernel-Boot', 'Winlogon', 'GroupPolicy', 'User Profiles Service', 'User Profile Service',
    'TerminalServices-LocalSessionManager', 'AppReadiness', 'Diagnostics-Performance', 'Service Control Manager', 'EventLog',
    'Application Error', 'Windows Error Reporting'

$text = [System.Collections.Generic.List[string]]::new()
function Write-Line([string] $line) {
    $text.Add($line)
    Write-Host $line
}

# Opens a program in the guest, and gives how many seconds that took. The program stays open.
function Open-Program([string] $name) {
    $how = [System.Diagnostics.ProcessStartInfo]::new($dsw, "open $name")
    $how.UseShellExecute = $false
    $how.RedirectStandardError = $true
    $how.RedirectStandardInput = $true
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    $process = [System.Diagnostics.Process]::Start($how)
    $process.StandardInput.Close()
    $said = @()
    while ($true) {
        $left = $Minutes * 60000 - $clock.ElapsedMilliseconds
        $line = $process.StandardError.ReadLineAsync()
        if ($left -le 0 -or -not $line.Wait([int] $left)) { throw "$name did not open in $Minutes minutes" }
        if ($null -eq $line.Result) { throw "$name did not open: $($said -join ' ')" }
        if ($line.Result -eq "$name is open") { return $clock.Elapsed.TotalSeconds }
        $said += $line.Result
    }
}

function Measure-Start([string] $title, [string] $folder, [string[]] $words) {
    New-Item -ItemType Directory -Path $folder | Out-Null
    $env:DSW_FOLDER = $folder
    $left = Join-Path $folder 'left'
    $env:DSW_KERNEL_WORDS = (@('--logs', $left) + $words) -join "`n"
    Write-Line ''
    Write-Line "== $title"
    & $dsw account tester
    if ($LASTEXITCODE -ne 0) { throw 'the account of the apps got no name' }
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    & $dsw system ready | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'the system of the guest did not get ready' }
    Write-Line ('made ready ahead in {0:n1} s' -f $clock.Elapsed.TotalSeconds)
    $begun = Get-Date
    $process = $null
    try {
        Write-Line ('notepad opened after {0:n1} s, with the first start of a new guest' -f (Open-Program 'notepad'))
        # The one that this run began. Another guest of this user's may be there.
        $process = Get-Process dsw-kernel -ErrorAction SilentlyContinue |
            Where-Object { $_.Path -eq $kernel -and $_.StartTime -ge $begun } | Sort-Object StartTime | Select-Object -First 1
        Write-Line ('charmap opened after {0:n1} s, with the guest running' -f (Open-Program 'charmap'))
    } catch {
        # What the log says until then is worth as much.
        Write-Line "it did not come to its end: $($_.Exception.Message)"
    } finally {
        $clock.Restart()
        & $dsw stop
        if ($process) { [void] $process.WaitForExit(180000) }
        Write-Line ('stopped in {0:n1} s' -f $clock.Elapsed.TotalSeconds)
    }

    Write-Line '-- its log'
    $log = Join-Path $folder 'guest.log'
    if (Test-Path $log) { Get-Content $log | Where-Object { $_ -match $wanted } | ForEach-Object { Write-Line $_ } }

    Write-Line '-- the records of the guest, by seconds after the run began'
    $events = foreach ($file in Get-ChildItem $left -Filter '*.evtx' -ErrorAction SilentlyContinue) {
        if ($file.Name -eq 'security.evtx') { continue }
        Get-WinEvent -Path $file.FullName -Oldest -ErrorAction SilentlyContinue |
            Select-Object TimeCreated, Id, ProviderName
    }
    $events | Where-Object {
        $name = $_.ProviderName -replace '^Microsoft-Windows-', ''
        $_.TimeCreated -ge $begun.AddMinutes(-1) -and $providers -contains $name
    } | Sort-Object TimeCreated | Group-Object {
        # Many of one kind in the same second are told once, with how many they are.
        '{0,8:n0} {1} {2}' -f ($_.TimeCreated - $begun).TotalSeconds, ($_.ProviderName -replace '^Microsoft-Windows-', ''), $_.Id
    } | ForEach-Object { Write-Line ($_.Name + $(if ($_.Count -gt 1) { " ($($_.Count) times)" })) }
}

$before = $env:DSW_FOLDER, $env:DSW_KERNEL_WORDS
$top = Join-Path ([System.IO.Path]::GetTempPath()) "dsw-start-times-$([guid]::NewGuid().ToString('n').Substring(0, 8))"
try {
    $computer = Get-CimInstance Win32_ComputerSystem
    Write-Line "DSW start times, $(Get-Date -Format 'yyyy-MM-dd HH:mm')"
    Write-Line ("$((Get-CimInstance Win32_Processor | Select-Object -First 1).Name.Trim()), $([Environment]::ProcessorCount) processors, " +
        "$([math]::Round($computer.TotalPhysicalMemory / 1GB)) GB, Windows build $([Environment]::OSVersion.Version.Build)")
    foreach ($part in $held | Where-Object { $_ -match '^dsw(disk|input)\.sys ' }) { Write-Line $part }
    Measure-Start 'all processors' (Join-Path $top 'all') @()
    Measure-Start 'one processor' (Join-Path $top 'one') @('--processors', '1')
} finally {
    $env:DSW_FOLDER, $env:DSW_KERNEL_WORDS = $before
    # Nothing here is to have a name in it. Should a line have one all the same, it is taken out.
    $private = $env:USERNAME, $env:COMPUTERNAME, $env:USERPROFILE, $Programs, $top | Where-Object { $_ -and $_.Length -gt 2 } |
        Sort-Object Length -Descending
    $clean = foreach ($line in $text) {
        foreach ($one in $private) { $line = $line -ireplace [regex]::Escape($one), '<...>' }
        $line
    }
    Set-Content -Path $Out -Value $clean -Encoding utf8
    Write-Host ''
    Write-Host "All of it is in $Out"
    if (Test-Path $top) { Write-Host "The two guests are in $top. Nobody needs them any more: remove that folder when you like." }
}
