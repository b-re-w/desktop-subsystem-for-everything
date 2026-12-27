# Builds DSW's programs into one folder, for this computer's own processor:
#
#   dsw.exe         the command
#   dsw-open.exe    what an entry of the start menu runs
#   dsw-kernel.exe  the kernel's process
#
#   pwsh subsystems/dsw/host/packaging/windows/build.ps1 -Out <folder>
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

# A computer may have no C runtime of its own.
$before = $env:RUSTFLAGS
$env:RUSTFLAGS = '-C target-feature=+crt-static'
try {
    cargo build --release --locked --manifest-path (Join-Path $dsw 'Cargo.toml') --target $target -p dsw-host -p dsw-host-kernel
    if ($LASTEXITCODE -ne 0) { throw "building for $target failed" }
    foreach ($program in 'dsw.exe', 'dsw-open.exe', 'dsw-kernel.exe') {
        Copy-Item (Join-Path $dsw "target/$target/release/$program") $Out
    }
} finally {
    $env:RUSTFLAGS = $before
}
