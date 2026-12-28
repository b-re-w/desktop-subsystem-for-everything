# Builds DSW's programs into one folder, for this computer's own processor:
#
#   dsw.exe         the command
#   dsw-open.exe    what an entry of the start menu runs
#   dsw-kernel.exe  the kernel's process
#
#   pwsh subsystems/dsw/host/packaging/windows/build.ps1 -Out <folder>
#
# They have inside what they put into a guest. The two programs that tell of its windows are built here first, for the
# processor of a guest (x86-64), unless DSW_SERVICE_PROGRAM and DSW_AGENT_PROGRAM name others.
#
# Nothing of the guest's own system is among them: the user installs that.
param(
    [Parameter(Mandatory)] [string] $Out
)
$ErrorActionPreference = 'Stop'

$processor = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture
$target = switch ($processor) {
    'X64' { 'x86_64-pc-windows-msvc' }
    'Arm64' { 'aarch64-pc-windows-msvc' }
    default { throw "DSW runs on no computer with a processor of the kind $processor" }
}
$dsw = (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path
New-Item -ItemType Directory -Force -Path $Out | Out-Null

$own = @{}
if ($processor -eq 'X64' -and -not $env:DSW_SERVICE_PROGRAM -and -not $env:DSW_AGENT_PROGRAM) {
    $guest = Join-Path $dsw 'target/guest/out'
    & "$dsw/guest/windows/build.ps1" -Out $guest
    $own = @{ DSW_SERVICE_PROGRAM = "$guest/dswservice.exe"; DSW_AGENT_PROGRAM = "$guest/dswagent.exe" }
}

# A computer may have no C runtime of its own.
$before = $env:RUSTFLAGS
$env:RUSTFLAGS = '-C target-feature=+crt-static'
try {
    foreach ($part in $own.GetEnumerator()) { Set-Item "Env:$($part.Key)" (Resolve-Path $part.Value).Path }
    cargo build --release --locked --manifest-path (Join-Path $dsw 'Cargo.toml') --target $target -p dsw-host -p dsw-host-kernel
    if ($LASTEXITCODE -ne 0) { throw "building for $target failed" }
    foreach ($program in 'dsw.exe', 'dsw-open.exe', 'dsw-kernel.exe') {
        Copy-Item (Join-Path $dsw "target/$target/release/$program") $Out
    }
} finally {
    $env:RUSTFLAGS = $before
    foreach ($name in $own.Keys) { Remove-Item "Env:$name" }
}
