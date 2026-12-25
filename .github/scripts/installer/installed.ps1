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

# The computer's entries of installed programs that are DSL's.
function Get-DslEntries {
    Get-ChildItem $Uninstall -ErrorAction SilentlyContinue | Get-ItemProperty |
        Where-Object { $_.DisplayName -eq 'Desktop Subsystem for Linux' }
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

# What of the computer setup could change and has to give back.
function Get-Computer {
    [ordered]@{
        Path = Get-SystemPath
        Services = @(Get-CimInstance Win32_Service | ForEach-Object Name | Sort-Object) -join ' '
        Drivers = @(Get-CimInstance Win32_SystemDriver | Where-Object Name -NotLike 'WinFsp*' | ForEach-Object Name | Sort-Object) -join ' '
        ProgramFiles = (Get-Acl $env:ProgramFiles).Sddl
        WslConfig = (Get-FileHash "$env:USERPROFILE\.wslconfig").Hash
        WslDistributions = @(Get-ChildItem 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss' -ErrorAction SilentlyContinue |
            ForEach-Object { $_.GetValue('DistributionName') }) -join ' '
    }
}

function Assert-SameComputer($Before) {
    $now = Get-Computer
    foreach ($what in $Before.Keys) {
        if ($now[$what] -ne $Before[$what]) { throw "$what was '$($Before[$what])' and is '$($now[$what])'" }
    }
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

# Runs `dsl` as a terminal does, and gives what it said.
function Invoke-Dsl {
    $text = & dsl @args
    if ($LASTEXITCODE -ne 0) { throw "dsl $args ended with ${LASTEXITCODE}: $text" }
    $text
}
