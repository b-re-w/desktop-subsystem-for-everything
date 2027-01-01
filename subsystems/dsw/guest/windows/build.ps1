# Builds the programs that tell the host of the guest's windows, for the processor of a guest (x86-64):
#
#   dswservice.exe  the service of the guest's system
#   dswagent.exe    what the service starts in each session
#   dswtext.dll     what puts the text of the host's input method into the apps, and dswtext32.dll for apps of 32 bits,
#                   where Rust has that target
#
#   pwsh subsystems/dsw/guest/windows/build.ps1 -Out <folder> [-Probe]
#
# With -Probe, which is for looking into a guest and never for what is shipped, the service starts dswprobe.exe
# (guest/picture) once somebody logged on, and has the host say what it measured. That one is built as well then.
#
# They are in every guest all the time, so they are built to be small, in a folder of their own beside the other builds.
param(
    [Parameter(Mandatory)] [string] $Out,
    [switch] $Probe
)
$ErrorActionPreference = 'Stop'

$target = 'x86_64-pc-windows-msvc'
$dsw = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$folder = Join-Path $dsw 'target/guest'
New-Item -ItemType Directory -Force -Path $Out | Out-Null

$how = @{
    # A new system has no C runtime of its own.
    RUSTFLAGS = '-C target-feature=+crt-static'
    CARGO_PROFILE_RELEASE_OPT_LEVEL = 's'
    CARGO_PROFILE_RELEASE_LTO = 'true'
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '1'
    CARGO_PROFILE_RELEASE_PANIC = 'abort'
}
$before = @{}
try {
    foreach ($one in $how.GetEnumerator()) {
        $before[$one.Key] = [Environment]::GetEnvironmentVariable($one.Key)
        Set-Item "Env:$($one.Key)" $one.Value
    }
    cargo build --release --locked --manifest-path (Join-Path $dsw 'Cargo.toml') --target $target --target-dir $folder -p dsw-guest-windows @(if ($Probe) { '-p', 'dsw-guest-picture', '--features', 'dsw-guest-windows/probe' })
    if ($LASTEXITCODE -ne 0) { throw "building for $target failed" }
    if ($Probe) { Copy-Item (Join-Path $folder "$target/release/dsw-picture-probe.exe") (Join-Path $Out 'dswprobe.exe') }
    foreach ($program in 'dswservice.exe', 'dswagent.exe') {
        Copy-Item (Join-Path $folder "$target/release/$program") $Out
    }
    # What puts the host's text into the apps. Apps of 32 bits load one of their own.
    cargo build --release --locked --manifest-path (Join-Path $dsw 'Cargo.toml') --target $target --target-dir $folder -p dsw-guest-text
    if ($LASTEXITCODE -ne 0) { throw "building the text service for $target failed" }
    Copy-Item (Join-Path $folder "$target/release/dswtext.dll") $Out
    $other = 'i686-pc-windows-msvc'
    if ((rustup target list --installed) -contains $other) {
        cargo build --release --locked --manifest-path (Join-Path $dsw 'Cargo.toml') --target $other --target-dir $folder -p dsw-guest-text
        if ($LASTEXITCODE -ne 0) { throw "building the text service for $other failed" }
        Copy-Item (Join-Path $folder "$other/release/dswtext.dll") (Join-Path $Out 'dswtext32.dll')
    } else {
        Write-Warning "the apps of 32 bits in the guest get no text of the host's input method: rustup target add $other"
    }
} finally {
    foreach ($one in $before.GetEnumerator()) {
        # One that was not there is taken away: an empty one is not the same for cargo.
        if ($null -eq $one.Value) {
            Remove-Item "Env:$($one.Key)" -ErrorAction SilentlyContinue
        } else {
            Set-Item "Env:$($one.Key)" $one.Value
        }
    }
}
