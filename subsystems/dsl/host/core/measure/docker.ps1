# Compares what Docker costs on DSL and on WSL 2 on one Windows computer. Docker is installed in both
# distributions from their own packages before, and nothing else runs in either.
#
#   pwsh docker.ps1 -Shell dsl,shell,-- -Processes dsl-hostd,dsx-process-kernel,dsx-process-host -Folder <folder> -Seen <its path in the distribution>
#   pwsh docker.ps1 -Shell wsl,-d,Ubuntu,-u,root,-- -Processes vmmemWSL -Folder C:\measure -Seen /mnt/c/measure
#
# Shell is the command that runs a program in the distribution, as root. Folder is one that the
# distribution sees at Seen. What is written is one table, with tabs between.
param(
    [Parameter(Mandatory)][string[]]$Shell,
    [Parameter(Mandatory)][string[]]$Processes,
    [string]$Folder = '',
    [string]$Seen = ''
)
$ErrorActionPreference = 'Stop'

$script = (Get-Content -Raw (Join-Path $PSScriptRoot 'docker.sh')) -replace "`r", ''
function Invoke-Part([string[]]$Part) {
    $program, $words = $Shell
    $script | & $program @words sh -s @Part
    if ($LASTEXITCODE -ne 0) { throw "$Part ended with $LASTEXITCODE" }
}

function Write-Row($What, $Value, $Unit) { "$What`t$Value`t$Unit" }

# The memory only one of the processes has, summed, and the most any of them shares with others:
# what they share is there once, however many of them there are.
function Write-Memory($When) {
    $filter = ($Processes | ForEach-Object { "Name = '$_' OR Name LIKE '$_#%'" }) -join ' OR '
    $them = @(Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter $filter)
    if (-not $them) { throw "none of $Processes runs, or Windows does not let this user see it" }
    $own = ($them | Measure-Object WorkingSetPrivate -Sum).Sum
    $shared = ($them | ForEach-Object { $_.WorkingSet - $_.WorkingSetPrivate } | Measure-Object -Maximum).Maximum
    $commit = ($them | Measure-Object PrivateBytes -Sum).Sum
    Write-Row "memory $When, private" ([math]::Round($own / 1MB)) MiB
    Write-Row "memory $When, shared at most once" ([math]::Round($shared / 1MB)) MiB
    Write-Row "memory $When, promised by Windows" ([math]::Round($commit / 1MB)) MiB
    Write-Row "memory $When, processes" $them.Count ''
}

Invoke-Part prepare
Invoke-Part clean
try {
    Write-Memory 'with no container'
    Invoke-Part (@('inside') + @($Seen | Where-Object { $_ }))

    Invoke-Part serve
    $url = 'http://localhost:3060'
    curl.exe --silent --output NUL --retry 20 --retry-connrefused --retry-delay 1 "$url/"
    # One after another over one connection, then each over its own, then 32 at a time.
    $begin = [Diagnostics.Stopwatch]::StartNew()
    curl.exe --silent --output NUL "$url/?[1-5000]"
    Write-Row 'a request from the host, one connection' ([math]::Round($begin.Elapsed.TotalMilliseconds / 5, 0)) us
    $begin.Restart()
    curl.exe --silent --output NUL --header 'Connection: close' "$url/?[1-2000]"
    Write-Row 'a request from the host, a connection each' ([math]::Round($begin.Elapsed.TotalMilliseconds / 2, 0)) us
    $begin.Restart()
    curl.exe --silent --output NUL --parallel --parallel-max 32 "$url/?[1-20000]"
    Write-Row 'requests from the host, 32 at a time' ([math]::Round(20000 / $begin.Elapsed.TotalSeconds)) /s
    $begin.Restart()
    curl.exe --silent --output NUL "$url/big"
    Write-Row 'from container to host' ([math]::Round(1024 / $begin.Elapsed.TotalSeconds)) MiB/s

    Invoke-Part three
    Start-Sleep -Seconds 60
    Write-Memory 'with three containers, after a minute'
} finally {
    Invoke-Part clean
}
Start-Sleep -Seconds 60
Write-Memory 'a minute after they are gone'
