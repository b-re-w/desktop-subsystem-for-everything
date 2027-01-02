# What WSL 1 and WSL 2 hold of the host's memory while nobody uses them, and how long a shell takes, with the image that
# DSL is measured with (rest.ps1) and after the same pause. Nothing of DSL runs meanwhile.
#
#   pwsh wsl.ps1 -Image <file> -Folder <a folder for this alone>
#
# Two lines for each. WSL ends a distribution by itself once nothing of the user's runs in it, and WSL 2 its machine
# after that: then it holds little, and the next shell starts all of it again. With a program of the user's that only
# sleeps it stays, as DSL's does without one.
#
# What is counted: the memory that the computer has in use more than before WSL was asked for anything, which has the
# machine, the kernel's own part for WSL 1 and everything else in it; and beside that what the processes say that came
# since: vmmem and vmwp (WSL 2's machine), wsl, wslservice, wslhost and wslrelay, and the distribution's own, which
# with WSL 1 are processes of Windows' (pico processes).
#
# A version that this computer cannot run has a line that says why. That is no failure of this.
param(
    [Parameter(Mandatory)][string]$Image,
    [Parameter(Mandatory)][string]$Folder,
    [int]$Rest = 90
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/host_memory.ps1"
# Else it writes UTF-16.
$env:WSL_UTF8 = '1'
New-Item -ItemType Directory -Force $Folder | Out-Null
$table = [System.Collections.Generic.List[string]]::new()
$table.Add(('system', 'first shell after the rest, ms', 'the next one, ms', 'in use on the computer more than before, MiB',
        'of all in use waits to be written, MiB', "WSL's processes, MiB", 'which', "the hypervisor's partitions, MiB") -join "`t")

# What wsl.exe said. Its exit code is in $script:code.
function Invoke-Wsl {
    $said = & wsl.exe @args 2>&1 | ForEach-Object { "$_".Replace("`0", '').Trim() } | Where-Object { $_ }
    $script:code = $LASTEXITCODE
    "wsl $($args -join ' '): $($script:code)" | Out-Host
    $said | Out-Host
    $said -join ' '
}

function Measure-Shell($name) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    & wsl.exe -d $name -u root -- true 2>&1 | Out-Host
    $took = $watch.ElapsedMilliseconds
    if ($LASTEXITCODE -ne 0) { throw "a shell ended with $LASTEXITCODE" }
    $took
}

function Get-Processes {
    Get-CimInstance Win32_PerfRawData_PerfProc_Process | Where-Object { $_.Name -ne '_Total' -and $_.Name -ne 'Idle' }
}

# A line of the table for what is there now, and then the two shells.
function Add-Line($system, $name) {
    $used, $waits = Get-InUse
    $came = @(Get-Processes | Where-Object { $known -notcontains $_.IDProcess })
    "came since: $(($came | ForEach-Object { "$($_.Name) $([math]::Round($_.WorkingSet / 1MB, 1))" }) -join ', ')" | Out-Host
    $windows = @{}
    Get-CimInstance Win32_Process | ForEach-Object { $windows[[int]$_.ProcessId] = $_.Name -like '*.exe' }
    # The machine has its memory as what others may see of it, and the others theirs as their own.
    $of = $came | Where-Object { $_.Name -match '^(vmmem|vmwp|wsl)' -or -not $windows[[int]$_.IDProcess] }
    $held = ($of | ForEach-Object { if ($_.Name -like 'vmmem*') { $_.WorkingSet } else { $_.WorkingSetPrivate } } |
            Measure-Object -Sum).Sum
    $partitions = Get-Partitions
    $first, $next = (Measure-Shell $name), (Measure-Shell $name)
    $table.Add(($system, $first, $next, [math]::Round($used - $before, 1), $waits, [math]::Round($held / 1MB, 1),
            (($of.Name | Sort-Object -Unique) -join ' '), $partitions) -join "`t")
    $table[-1] | Out-Host
}

$null = Invoke-Wsl --version
$null = Invoke-Wsl --status
$null = Invoke-Wsl --list --verbose
foreach ($version in 1, 2) {
    $name = "measured-$version"
    $null = Invoke-Wsl --shutdown
    Start-Sleep -Seconds 30
    $before, $null = Get-InUse
    $known = @((Get-Processes).IDProcess)
    $said = Invoke-Wsl --import $name (Join-Path $Folder $name) $Image --version $version
    if ($code -ne 0) {
        # It may be packed in a way that this version does not know.
        $plain = Join-Path $Folder 'plain'
        if (-not (Test-Path $plain)) { 7z.exe x $Image "-o$plain" -y 2>&1 | Select-Object -Last 3 | Out-Host }
        $tar = Get-ChildItem $plain -File -ErrorAction Ignore | Select-Object -First 1
        if ($tar) { $said = Invoke-Wsl --import $name (Join-Path $Folder $name) $tar.FullName --version $version }
    }
    if ($code -ne 0) {
        $table.Add("WSL $version`tnot measured, as the image could not be imported ($code): $said")
        continue
    }
    try {
        $said = Invoke-Wsl -d $name -u root --exec uname -r
        if ($code -ne 0) { throw "it does not start ($code): $said" }
        $null = Measure-Shell $name
        Start-Sleep -Seconds $Rest
        Add-Line "WSL $version, nothing of the user's runs" $name
        $stays = Start-Process wsl.exe -ArgumentList '-d', $name, '-u', 'root', '--', 'sleep', '100000' -PassThru -WindowStyle Hidden
        $null = (Measure-Shell $name), (Measure-Shell $name)
        Start-Sleep -Seconds $Rest
        if ($stays.HasExited) { throw 'what keeps it running ended' }
        Add-Line "WSL $version, kept running" $name
    } catch {
        $table.Add("WSL $version`tnot measured: $_")
    } finally {
        $null = Invoke-Wsl --shutdown
        $null = Invoke-Wsl --unregister $name
    }
}
"== the table of WSL"
$table
exit 0
