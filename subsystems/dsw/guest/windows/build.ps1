# Builds the two programs that tell the host of the guest's windows, for the processor of a guest (x86-64):
#
#   dswservice.exe  the service of the guest's system
#   dswagent.exe    what the service starts in each session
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
