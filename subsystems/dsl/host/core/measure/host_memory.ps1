# What the computer's memory is used for, for the measurements beside this file. To be read with `.`.

# What the computer has in use, and how much of that only waits to be written to the disk, in MiB: the median of some
# looks. Each system counts its own memory in another way (processes, a virtual machine, processes that are none of
# Windows'), and this counts all of them alike: what is in use more than before the system was there.
function Get-InUse {
    $all = (Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory
    $looks = foreach ($look in 1..7) {
        $now = Get-CimInstance Win32_PerfRawData_PerfOS_Memory
        [pscustomobject]@{ Used = ($all - $now.AvailableBytes) / 1MB; Waits = $now.ModifiedPageListBytes / 1MB }
        Start-Sleep -Seconds 2
    }
    $middle = { param($what) [math]::Round(($looks.$what | Sort-Object)[3], 1) }
    (& $middle Used), (& $middle Waits)
}

# What the hypervisor was given for each partition but the host's own, in MiB, or nothing where it does not say.
function Get-Partitions {
    $sets = @(Get-Counter -ListSet '*Hypervisor*Partition*' -ErrorAction Ignore |
            Where-Object { $_.CounterSetName -notlike '*Root*' -and $_.Counter -like '*Deposited Pages*' })
    if (-not $sets) { return '' }
    $sum = 0
    foreach ($set in $sets) {
        # A set without an instance is an error: no partition is there.
        $them = Get-Counter "\$($set.CounterSetName)(*)\Deposited Pages" -ErrorAction Ignore
        $sum += ($them.CounterSamples | Where-Object InstanceName -NE '_total' | Measure-Object CookedValue -Sum).Sum
    }
    [math]::Round($sum * 4096 / 1MB, 1)
}

# Which counters there are for that, once, for who reads the log.
function Show-Partitions {
    Get-Counter -ListSet '*Hypervisor*Partition*' -ErrorAction Ignore | ForEach-Object {
        "$($_.CounterSetName): $((($_.PathsWithInstances -like '*Deposited*') | Select-Object -First 12) -join ' ')"
    } | Out-Host
}
