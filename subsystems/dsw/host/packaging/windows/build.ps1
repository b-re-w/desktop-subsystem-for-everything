# Builds what the sandbox is made of into one folder: `dsw.exe`, and the library its apps' programs
# are given, for programs of this computer's 64 bits and for those of 32. Detours finds the one that fits a program by the
# two digits in the name, so both are needed: many installers are programs of 32 bits.
#
#   pwsh subsystems/dsw/host/packaging/windows/build.ps1 -Out <folder>
#
# It needs the compiler for the 32-bit library once: rustup target add i686-pc-windows-msvc
#
# Every app of the sandbox reads the libraries, so the folder they are installed to must let app
# containers read: `Program Files` does.
param(
    [Parameter(Mandatory)] [string] $Out
)
$ErrorActionPreference = 'Stop'

$processor = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture
$wide = switch ($processor) {
    'X64' { 'x86_64-pc-windows-msvc' }
    'Arm64' { 'aarch64-pc-windows-msvc' }
    default { throw "the sandbox runs on no computer with a processor of the kind $processor" }
}
$dsw = (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path
& (Join-Path $dsw 'host/platform/windows/detours/fetch.ps1')
New-Item -ItemType Directory -Force -Path $Out | Out-Null

# A computer may have no C runtime for programs of 32 bits, and a program that cannot load the
# library does not start.
$before = $env:RUSTFLAGS
$env:RUSTFLAGS = '-C target-feature=+crt-static'
try {
    $builds = @(
        @{ Target = $wide; Crates = '-p', 'dsw-inside', '-p', 'dsw-host'; Bits = 64 }
        @{ Target = 'i686-pc-windows-msvc'; Crates = '-p', 'dsw-inside'; Bits = 32 }
    )
    foreach ($build in $builds) {
        $target = $build.Target
        cargo build --release --locked --manifest-path (Join-Path $dsw 'Cargo.toml') --target $target @($build.Crates)
        if ($LASTEXITCODE -ne 0) { throw "building for $target failed" }
        $built = Join-Path $dsw "target/$target/release"
        Copy-Item (Join-Path $built 'dsw_inside.dll') (Join-Path $Out "dsw-inside$($build.Bits).dll")
    }
    foreach ($program in 'dsw.exe', 'dsw-open.exe') {
        Copy-Item (Join-Path $dsw "target/$wide/release/$program") $Out
    }
} finally {
    $env:RUSTFLAGS = $before
}
