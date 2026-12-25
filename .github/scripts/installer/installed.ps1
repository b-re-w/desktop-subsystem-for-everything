# What the installer test asks of a computer with DSL, before, with and without it. Dot-source it:
#
#   . .github/scripts/installer/installed.ps1

$script:Programs = "$env:ProgramFiles\DSL"
$script:Key = 'HKLM:\SOFTWARE\thisisthepy\DSL'
$script:Uninstall = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall',
    'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall'

function Invoke-Setup([string]$Setup, [string[]]$With, [string]$Log) {
    $run = Start-Process $Setup -PassThru -ArgumentList ($With + '/log' + "`"$PWD\logs\$Log.log`"")
    $null = $run.Handle
    if (-not $run.WaitForExit(600000)) { throw "$Setup $With did not end within ten minutes" }
    if ($run.ExitCode -ne 0) { throw "$Setup $With ended with $($run.ExitCode)" }
}

# DSL's keys among the installed programs: setup's own, and that of the package inside it, which
# Windows does not list (SystemComponent).
function Get-DslKeys {
    Get-ChildItem $Uninstall -ErrorAction SilentlyContinue | Get-ItemProperty |
        Where-Object { $_.DisplayName -eq 'Desktop Subsystem for Linux' }
}

# The entries of DSL that Windows lists among the installed programs.
function Get-DslEntries {
    Get-DslKeys | Where-Object { $_.SystemComponent -ne 1 }
}

# Windows lists DSL once, and no key of another version is left.
function Assert-OneDslEntry {
    $keys = @(Get-DslKeys)
    $listed = @(Get-DslEntries).Count
    if ($listed -ne 1 -or $keys.Count -ne 2) {
        $keys | Format-List PSPath, DisplayName, DisplayVersion, SystemComponent, UninstallString, QuietUninstallString | Out-Host
        throw "Windows lists $listed entries of DSL and has $($keys.Count) keys of it, not 1 and 2"
    }
}

function Get-SystemPath {
    (Get-Item 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Environment').GetValue('Path', '', 'DoNotExpandEnvironmentNames')
}

# A terminal opened now has this path.
function Update-Path {
    $env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User')
}

Add-Type -Namespace Dsl -Name Icons -MemberDefinition @'
[DllImport("shell32.dll", CharSet = CharSet.Unicode)]
public static extern uint ExtractIconEx(string file, int index, IntPtr large, IntPtr small, uint count);
'@

# How many icons a program carries.
function Get-IconCount([string]$Program) {
    [Dsl.Icons]::ExtractIconEx($Program, -1, [IntPtr]::Zero, [IntPtr]::Zero, 0)
}

function Get-DslFirewallRules {
    Get-NetFirewallApplicationFilter -PolicyStore PersistentStore |
        Where-Object { [Environment]::ExpandEnvironmentVariables($_.Program) -eq "$Programs\dsl-process.exe" } |
        Get-NetFirewallRule
}

function Get-DslProcesses {
    Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -like "$Programs\*" }
}

# What of the computer setup could change and has to give back. WinFsp's service and driver come
# with setup and stay. A service of each user's has the number of their session at its end.
function Get-Computer {
    [ordered]@{
        Path = Get-SystemPath
        Services = @(Get-CimInstance Win32_Service | Where-Object Name -NotLike 'WinFsp*' | ForEach-Object { $_.Name -replace '_[0-9a-f]{4,}$' } | Sort-Object -Unique)
        Drivers = @(Get-CimInstance Win32_SystemDriver | Where-Object Name -NotLike 'WinFsp*' | ForEach-Object Name | Sort-Object -Unique)
        ProgramFiles = (Get-Acl $env:ProgramFiles).Sddl
        WslConfig = (Get-FileHash "$env:USERPROFILE\.wslconfig").Hash
        WslDistributions = @(Get-ChildItem 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss' -ErrorAction SilentlyContinue |
            ForEach-Object { $_.GetValue('DistributionName') })
    }
}

function Assert-SameComputer($Before) {
    $now = Get-Computer
    $changes = foreach ($what in $Before.Keys) {
        Compare-Object @($Before[$what]) @($now[$what]) | ForEach-Object {
            "$what $(if ($_.SideIndicator -eq '=>') { 'has now' } else { 'has no more' }): $($_.InputObject)"
        }
    }
    if ($changes) { throw "the computer is not as it was: $($changes -join '; ')" }
}

# Runs a program as another user of the computer, and gives what it said. It waits for the
# program alone, not for the service it leaves running.
function Invoke-As([pscredential]$User, [string]$Program, [string[]]$With) {
    $said = "$env:PUBLIC\dsl-said.txt", "$env:PUBLIC\dsl-error.txt"
    $run = Start-Process $Program -Credential $User -LoadUserProfile -WorkingDirectory $env:PUBLIC -PassThru -WindowStyle Hidden `
        -ArgumentList $With -RedirectStandardOutput $said[0] -RedirectStandardError $said[1]
    $null = $run.Handle
    if (-not $run.WaitForExit(600000)) { throw "$Program $With did not end within ten minutes" }
    $text = Get-Content $said -ErrorAction SilentlyContinue
    if ($run.ExitCode -ne 0) { throw "$Program $With ended with $($run.ExitCode): $text" }
    $text
}

# Linux of a user was shut down, and not cut off, when it last ran. The guest's first process says
# so once the distribution's systemd has powered itself off, and the log is kept until the next
# start.
function Assert-ShutDown([string]$UserFolder) {
    $said = Get-Content "$UserFolder\AppData\Local\DSL\dsl.log"
    if ($said -match 'dsl-init: .* powered off') { return }
    $said | Out-Host
    throw "Linux of $UserFolder was not shut down"
}

# Runs `dsl` as a terminal does, and gives what it said.
function Invoke-Dsl {
    $text = & dsl @args
    if ($LASTEXITCODE -ne 0) { throw "dsl $args ended with ${LASTEXITCODE}: $text" }
    $text
}
