# Builds what the sandbox is made of into one folder: `dsw.exe`, and the library its apps' programs
# are given, once for each kind of program the computer runs. The one that fits a program is found
# by the end of its name, so all are needed: many installers are programs of 32 bits.
#
#   dsw-inside64.dll    programs of the computer's own processor
#   dsw-inside32.dll    programs of 32 bits
#   dsw-insidex64.dll   programs of x64, on an ARM64 computer alone
#
# So is `dsw-package.exe`, which installs packages of the system's installer (`.msi`) inside an app's
# container: a package may bring libraries for each kind of program.
#
# And so are `dsw-helper64.exe`, for the computer's own processor, and `dsw-helper32.exe`: a program
# of one word size has the other's helper give the programs it starts their library.
#
#   pwsh subsystems/dsw/host/packaging/windows/build.ps1 -Out <folder>
#
# It needs the compiler for the 32-bit library once: rustup target add i686-pc-windows-msvc
# On ARM64 it needs the one for x64 as well: rustup target add x86_64-pc-windows-msvc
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
        @{ Target = $wide; Crates = '-p', 'dsw-inside', '-p', 'dsw-package', '-p', 'dsw-helper', '-p', 'dsw-host'; End = '64' }
        @{ Target = 'i686-pc-windows-msvc'; Crates = '-p', 'dsw-inside', '-p', 'dsw-package', '-p', 'dsw-helper'; End = '32' }
    )
    if ($processor -eq 'Arm64') {
        $builds += @{ Target = 'x86_64-pc-windows-msvc'; Crates = '-p', 'dsw-inside', '-p', 'dsw-package'; End = 'x64' }
    }
    foreach ($build in $builds) {
        $target = $build.Target
        cargo build --release --locked --manifest-path (Join-Path $dsw 'Cargo.toml') --target $target @($build.Crates)
        if ($LASTEXITCODE -ne 0) { throw "building for $target failed" }
        $built = Join-Path $dsw "target/$target/release"
        Copy-Item (Join-Path $built 'dsw_inside.dll') (Join-Path $Out "dsw-inside$($build.End).dll")
        # The one for the computer's own processor has no end.
        $end = $build.End -eq '64' ? '' : $build.End
        Copy-Item (Join-Path $built 'dsw-package.exe') (Join-Path $Out "dsw-package$end.exe")
        if ($build.End -ne 'x64') {
            Copy-Item (Join-Path $built 'dsw-helper.exe') (Join-Path $Out "dsw-helper$($build.End).exe")
        }
    }
    foreach ($program in 'dsw.exe', 'dsw-open.exe') {
        Copy-Item (Join-Path $dsw "target/$wide/release/$program") $Out
    }
} finally {
    $env:RUSTFLAGS = $before
}
