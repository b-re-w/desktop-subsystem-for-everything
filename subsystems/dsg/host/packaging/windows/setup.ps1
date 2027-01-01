# Builds DSG's setup for Windows on x64, dsg-setup-<version>-x64.exe in subsystems\dsg\target\installer:
#
#   setup.ps1 -Version 0.1.0 -Kernel <folder> -System <folder> [-Certificate <thumbprint>] [-Timestamp <url>]
#
# -Version is a release's (0.1.0) or a development build's (0.1.0-dev.7).
# -Kernel is the folder with the kernel that dsx/kernel/xnu/build.sh made on Linux (kernel), its licences
# (licences).
# -System is the folder with the guest's system that subsystems/dsg/userland/build.py made there: system.hfs,
# data.hfs and its licences (licences).
# -Certificate signs every program and package, as apps\setup\package.mingw\package.ps1 says.
#
# It needs Rust, the .NET SDK, uv or Python, and WiX 5 (dotnet tool install wix --version 5.0.2).
param(
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$Kernel,
    [Parameter(Mandatory)][string]$System,
    [string]$Certificate,
    [string]$Timestamp
)
$ErrorActionPreference = 'Stop'

$dsg = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
$root = (Resolve-Path (Join-Path $dsg '..\..')).Path
. "$root\apps\setup\package.mingw\package.ps1"
$null = Get-PackageVersion $Version

$out = Join-Path $dsg 'target\installer'
$stage = Join-Path $out 'stage'
Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $stage | Out-Null

# The C library is inside the programs: a new Windows does not have the one they would need beside them.
$target = 'x86_64-pc-windows-msvc'
$flags = $env:RUSTFLAGS
$env:DSG_VERSION = $Version
$env:RUSTFLAGS = "$flags -C target-feature=+crt-static".Trim()
try {
    cargo build --release --locked --target $target --manifest-path "$dsg\Cargo.toml" -p dsg-host-core -p dsg-host-kernel --bin dsg --bin dsg-hostd --bin dsg-kernel --bin dsg-process
    Assert-Success "building DSG's programs"
} finally {
    $env:RUSTFLAGS = $flags
    Remove-Item Env:DSG_VERSION
}
Copy-Item (@('dsg', 'dsg-hostd', 'dsg-kernel', 'dsg-process') | ForEach-Object { "$dsg\target\$target\release\$_.exe" }) $stage
Copy-Item "$Kernel\kernel" "$stage\dsg-xnu"
Copy-Item "$System\system.hfs" "$stage\dsg-system"
Copy-Item "$System\data.hfs" "$stage\dsg-data"
# What the terminal shows beside its profile.
Copy-Item "$PSScriptRoot\setup-ui\logo.png" "$stage\dsg.png"
$terminal = Join-Path $out 'profiles.json'
& "$stage\dsg.exe" --terminal-profile | Set-Content -Encoding utf8NoBOM $terminal
Assert-Success 'writing the profile for the terminal'

$notices = @("$root\subsystems\dsl\host\packaging\licenses\notices.py", "$stage\licenses", '--of', 'dsg', '--version', $Version,
    '--windows', '--host', $target, '--kernel', "$Kernel\licences", '--system', "$System\licences")
if (Get-Command uv -ErrorAction SilentlyContinue) { uv run --no-project @notices } else { python @notices }
Assert-Success 'writing the licences'

$setup = @{
    Name = 'DSG'
    Version = $Version
    Stage = $stage
    Out = $out
    Parts = @(
        'dsg.exe'                       # the command
        'dsg-hostd.exe'                 # runs the guest for it
        'dsg-kernel.exe'                # runs the guest's kernel
        'dsg-process.exe'               # each process of the guest
        'dsg-xnu'                       # the guest's kernel
        'dsg-system'                    # the guest's system
        'dsg-data'                      # what a user's disk begins as
        'dsg.png'
        'licenses\NOTICE.txt'
        'licenses\LICENSE.txt'
        'licenses\crates.txt'
        'licenses\rust-library.html'
        'licenses\xnu.txt'
        'licenses\system.txt'
        'licenses\libpthread.txt'
        'licenses\hfs.txt'
        'licenses\bearssl.txt'
        'licenses\monocypher.md'
        'licenses\minidarwin.txt'
        'licenses\wix-ms-rl.txt'
    )
    Command = 'dsg.exe'
    Terminal = $terminal
    Resources = 'dsg-exe-resources'
    Own = "$PSScriptRoot\setup-ui"
    PackageCode = '7fc85b6e-7987-4c3a-9f2a-287bbd0ecd9a'
    BundleCode = '48be968a-e7bd-4be7-8876-45a11cb4131b'
    Comments = 'DSG is an independent open source project, not affiliated with or endorsed by Apple or Microsoft. macOS is a trademark of Apple Inc., registered in the U.S. and other countries.'
    Certificate = $Certificate
    Timestamp = $Timestamp
}
New-SubsystemSetup @setup
