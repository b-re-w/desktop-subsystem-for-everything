# Builds DSL's setup for Windows:
#
#   build.ps1 -Version 0.1.0 -Kernel <vmlinux> -FirstFiles <dsl-first-files.cpio> -Cuda <folder>
#             [-Arch x64|arm64] [-Settings <folder>] [-Certificate <thumbprint>] [-Timestamp <url>]
#             [-Pieces <folder of the lists of system-pieces.sh>]
#
# It builds the host's programs and the setup screens, puts everything an installed DSL has in
# target\installer\stage, checks that nothing is missing, and makes dsl-<version>-<arch>.msi and
# setup-<version>-<arch>.exe in target\installer. The kernel, the guest's first files and its CUDA
# libraries are built on Linux (subsystems/dsl/kernel/build.sh, guest/first-files.sh and
# guest/cuda/libraries.sh); the folder of the settings app is what its own build makes.
#
# -Version is a release's (0.1.0) or a development build's (0.1.0-dev.7).
# -Certificate signs every program, library and package with the certificate of that thumbprint in
# the user's or the computer's store. The key stays where the store has it. Without one nothing is
# signed.
#
# It needs Rust, the .NET SDK, uv or Python, and WiX 5 (dotnet tool install wix --version 5.0.2).
param(
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$Kernel,
    [Parameter(Mandatory)][string]$FirstFiles,
    [Parameter(Mandatory)][string]$Cuda,
    [ValidateSet("x64", "arm64")][string]$Arch = "x64",
    [string]$Settings,
    [string]$Pieces,
    [string]$Certificate,
    [string]$Timestamp
)
$ErrorActionPreference = "Stop"

function Assert-Success([string]$what) {
    if ($LASTEXITCODE -ne 0) { throw "$what failed with exit code $LASTEXITCODE" }
}

# Runs WiX. What it warns of is a package that is not what this script asked for, so a warning
# fails the build as an error does.
function Invoke-Wix([string]$what, [string[]]$with) {
    wix @with 2>&1 | ForEach-Object { "$_" } | Tee-Object -Variable said | Out-Host
    Assert-Success $what
    $warnings = @($said | Where-Object { $_ -match 'warning\s+WIX\d+' })
    if ($warnings) { throw "$what gave $($warnings.Count) warning(s): $($warnings -join '; ')" }
}

# The files the package $msi installs, by their paths in its folder INSTALLFOLDER, with their sizes.
function Get-PackagedFiles([string]$msi) {
    $call = { param($of, $name, $how, $with) $of.GetType().InvokeMember($name, $how, $null, $of, $with) }
    # The package's file is held until the last of these is let go.
    $free = { param($of) $null = [Runtime.InteropServices.Marshal]::FinalReleaseComObject($of) }
    $installer = New-Object -ComObject WindowsInstaller.Installer
    $database = & $call $installer OpenDatabase InvokeMethod @($msi, 0)
    $read = {
        param($query, $columns)
        $view = & $call $database OpenView InvokeMethod @($query)
        $null = & $call $view Execute InvokeMethod $null
        while ($row = & $call $view Fetch InvokeMethod $null) {
            , @(foreach ($column in 1..$columns) { & $call $row StringData GetProperty @([int]$column) })
            & $free $row
        }
        $null = & $call $view Close InvokeMethod $null
        & $free $view
    }
    try {
        $above = @{}; $named = @{}
        foreach ($row in & $read 'SELECT `Directory`, `Directory_Parent`, `DefaultDir` FROM `Directory`' 3) {
            $above[$row[0]] = $row[1]
            # "<short>|<long>", and after a colon the name in the source.
            $named[$row[0]] = (($row[2] -split ':')[0] -split '\|')[-1]
        }
        foreach ($row in & $read 'SELECT `File`.`FileName`, `File`.`FileSize`, `Component`.`Directory_` FROM `File`, `Component` WHERE `File`.`Component_` = `Component`.`Component`' 3) {
            $path = ($row[0] -split '\|')[-1]
            for ($at = $row[2]; $at -ne 'INSTALLFOLDER'; $at = $above[$at]) {
                if (-not $at) { throw "$msi installs $path outside DSL's folder" }
                $path = "$($named[$at])\$path"
            }
            "$path $($row[1])"
        }
    } finally {
        & $free $database
        & $free $installer
    }
}

# A development build is newer than the release before the one it leads to, and older than that
# one: its number is the fourth of the version, after the release before.
if ($Version -match '^(\d+)\.(\d+)\.(\d+)-dev\.(\d+)$') {
    $major = [int]$Matches[1]; $minor = [int]$Matches[2]; $patch = [int]$Matches[3]; $build = [int]$Matches[4]
    if ($build -gt 65535) { throw "the development build number $build is above 65535, which a package's version cannot hold" }
    if ($patch -gt 0) { $patch -= 1 }
    elseif ($minor -gt 0) { $minor -= 1; $patch = 65534 }
    elseif ($major -gt 0) { $major -= 1; $minor = 255; $patch = 65534 }
    else { throw "$Version leads to no release" }
    $packageVersion = "$major.$minor.$patch.$build"
} elseif ($Version -match '^\d+\.\d+\.\d+$') {
    $packageVersion = $Version
} else {
    throw "$Version is neither a release's version (0.1.0) nor a development build's (0.1.0-dev.7)"
}

$dsl = (Resolve-Path (Join-Path $PSScriptRoot "..\..\..")).Path
$root = (Resolve-Path (Join-Path $dsl "..\..")).Path
$out = Join-Path $dsl "target\installer"
$stage = Join-Path $out "stage"
Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $stage | Out-Null

# --- The host's programs. The C library is inside them: a new Windows does not have the one they
# would need beside them.
$target = if ($Arch -eq "arm64") { "aarch64-pc-windows-msvc" } else { "x86_64-pc-windows-msvc" }
$flags = $env:RUSTFLAGS
$env:DSL_VERSION = $Version
$env:RUSTFLAGS = "$flags -C target-feature=+crt-static".Trim()
try {
    cargo build --release --target $target --manifest-path "$dsl\Cargo.toml" -p dsl-host-core -p dsl-host-cuda -p dsl-host-kernel --bins
    Assert-Success "building DSL's programs"
    cargo build --release --target $target --manifest-path "$dsl\Cargo.toml" -p dsl-setup-actions --lib
    Assert-Success "building setup's actions"
} finally {
    $env:RUSTFLAGS = $flags
    Remove-Item Env:DSL_VERSION
}
$own = "$dsl\target\$target\release"
Copy-Item "$own\dsl.exe", "$own\dsl-hostd.exe", "$own\dsl-open.exe", "$own\dsl-wm.exe", "$own\dsl-app-window.exe", "$own\dsl-cuda.exe", "$own\dsl-kernel.exe", "$own\dsl-process.exe", "$own\dsl-notice.exe" $stage
$actions = Join-Path $out "dsl_setup_actions.dll"
Copy-Item "$own\dsl_setup_actions.dll" $actions

# --- The guest's files.
Copy-Item $Kernel "$stage\vmlinux"
Copy-Item $FirstFiles "$stage\dsl-first-files.cpio"
# The lists of the distributions that come in pieces.
if ($Pieces) { Copy-Item "$Pieces\*.pieces" $stage }
New-Item -ItemType Directory "$stage\cuda" | Out-Null
Copy-Item "$Cuda\*" "$stage\cuda"
if ($Settings) { Copy-Item -Recurse $Settings "$stage\settings" }

# --- The licences.
$notices = @("$dsl\host\packaging\licenses\notices.py", "$stage\licenses", "--version", $Version, "--windows", "--host", $target,
    "--guest", $(if ($Arch -eq "arm64") { "aarch64-unknown-linux-musl" } else { "x86_64-unknown-linux-musl" }))
if (Get-Command uv -ErrorAction SilentlyContinue) { uv run --no-project @notices } else { python @notices }
Assert-Success "writing the licences"

# --- What an installed DSL opens, by the names it opens it with.
$parts = @(
    "dsl.exe"                       # the command, and what opens a distribution's shell
    "dsl-hostd.exe"                 # each user's service
    "dsl-open.exe"                  # opens a file of the host in a distribution's app
    "dsl-wm.exe"                    # places the windows of the distributions' apps
    "dsl-app-window.exe"            # has the windows of one app
    "dsl-cuda.exe"                  # calls the NVIDIA driver for the distributions
    "dsl-kernel.exe"                # runs the guest's kernel
    "dsl-process.exe"               # each process of a distribution
    "dsl-notice.exe"                # is started before one of those is ended from outside
    "vmlinux"                       # the guest's kernel
    "dsl-first-files.cpio"          # the guest's first program and DSL's parts of it
    "cuda\libcuda.so.1"             # what a distribution's programs load CUDA by
    "cuda\libnvidia-ml.so.1"        # and NVML
    "licenses\NOTICE.txt"
    "licenses\LICENSE.txt"
    "licenses\gpl-2.0.txt"
    "licenses\crates.txt"
    "licenses\rust-library.html"
    "licenses\guest-libraries.txt"
    "licenses\wix-ms-rl.txt"
    "licenses\winfsp.txt"
)
if ($Settings) {
    $parts += "settings\DsxSettings.exe", "settings\DsxSettings.exe.config", "settings\NOTICE.txt"
}
$missing = $parts | Where-Object {
    $file = Get-Item (Join-Path $stage $_) -ErrorAction SilentlyContinue
    -not $file -or $file.Length -eq 0
}
if ($missing) { throw "the package would be without $($missing -join ', ')" }
$machine = if ($Arch -eq "arm64") { 0xB7 } else { 0x3E }
$header = [byte[]]::new(20)
$stream = [System.IO.File]::OpenRead("$stage\vmlinux")
try { $stream.ReadExactly($header, 0, 20) } finally { $stream.Dispose() }
if ([System.BitConverter]::ToUInt16($header, 18) -ne $machine) { throw "$Kernel is not a kernel for $Arch" }
foreach ($program in Get-ChildItem $stage -Filter *.exe) {
    $bytes = [System.Text.Encoding]::Latin1.GetString([System.IO.File]::ReadAllBytes($program.FullName))
    if ($bytes -match "VCRUNTIME140") { throw "$($program.Name) needs the Visual C++ runtime, which Windows does not come with" }
}

# --- What Windows shows of a program: every one has a name, DSL's product, its version and an icon.
Add-Type -Namespace Dsl -Name Icons -MemberDefinition @'
[DllImport("shell32.dll", CharSet = CharSet.Unicode)]
public static extern uint ExtractIconEx(string file, int index, IntPtr large, IntPtr small, uint count);
'@
foreach ($program in Get-ChildItem $stage -Recurse -Filter *.exe) {
    $says = $program.VersionInfo
    $lacks = @(
        if (-not $says.FileDescription -or $says.FileDescription -match '\.exe$') { "a name" }
        if (-not $says.ProductName) { "a product" }
        if ($says.CompanyName -ne "ThisIsThePy") { "its publisher" }
        if ($says.ProductVersion -ne $Version) { "the version $Version (it says '$($says.ProductVersion)')" }
        if ([Dsl.Icons]::ExtractIconEx($program.FullName, -1, [IntPtr]::Zero, [IntPtr]::Zero, 0) -eq 0) { "an icon" }
    )
    if ($lacks) { throw "$($program.Name) does not carry $($lacks -join ', '): give it dsl-exe-resources in its build script" }
}

# --- The setup screens.
$screens = Join-Path $out "setup-ui"
dotnet build "$PSScriptRoot\setup-ui\DslSetup.csproj" -c Release -o $screens "-p:Version=$packageVersion" "-p:InformationalVersion=$Version"
Assert-Success "building the setup screens"

# --- WiX's extensions and WinFsp's package, downloaded once.
function Get-Extension([string]$package, [string]$library) {
    $folder = Join-Path $out "downloads\$package-5.0.2"
    $file = Join-Path $folder "wixext5\$library"
    if (-not (Test-Path $file)) {
        New-Item -ItemType Directory -Force $folder | Out-Null
        Invoke-WebRequest "https://api.nuget.org/v3-flatcontainer/$package/5.0.2/$package.5.0.2.nupkg" -OutFile "$folder\package.zip"
        Expand-Archive "$folder\package.zip" $folder -Force
    }
    $file
}
$bal = Get-Extension "wixtoolset.bal.wixext" "WixToolset.BootstrapperApplications.wixext.dll"
$util = Get-Extension "wixtoolset.util.wixext" "WixToolset.Util.wixext.dll"
$pin = Get-Content -Raw "$PSScriptRoot\winfsp.json" | ConvertFrom-Json
$winfsp = Join-Path $out "downloads\winfsp-$($pin.version).msi"
if (-not (Test-Path $winfsp)) { Invoke-WebRequest $pin.url -OutFile $winfsp }
$sum = (Get-FileHash -Algorithm SHA256 $winfsp).Hash
if ($sum -ne $pin.sha256) {
    Remove-Item $winfsp
    throw "WinFsp's package has the SHA-256 $sum, and winfsp.json has $($pin.sha256)"
}

# --- Signing.
function Set-Signature([string[]]$files) {
    if (-not $Certificate) { return }
    $signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\signtool.exe" |
        Sort-Object { [version]$_.Directory.Parent.Name } | Select-Object -Last 1
    if (-not $signtool) { throw "signing needs signtool.exe of the Windows SDK" }
    $place = if (Test-Path "Cert:\LocalMachine\My\$Certificate") { @("/sm") } else { @() }
    $time = if ($Timestamp) { @("/tr", $Timestamp, "/td", "sha256") } else { @() }
    & $signtool.FullName sign /q /fd sha256 /sha1 $Certificate @place @time /d "Desktop Subsystem for Linux" @files
    Assert-Success "signing $($files -join ', ')"
}
Set-Signature (@(Get-ChildItem $stage -Recurse -Include *.exe, *.dll | ForEach-Object FullName) + $actions + "$screens\DslSetup.exe")

# --- The package and setup.exe.
$msi = Join-Path $out "dsl-$Version-$Arch.msi"
$setup = Join-Path $out "setup-$Version-$Arch.exe"
$common = @("-arch", $Arch, "-d", "Arch=$Arch", "-d", "Version=$packageVersion", "-d", "ProductName=Desktop Subsystem for Linux")
Push-Location $PSScriptRoot
try {
    $app = if ($Settings) { @("-d", "Settings=1") } else { @() }
    # Whether Windows may start a program of DSL's as another ends: one that is signed, or of a development build.
    $ends = if ($Certificate -or $Version -match '-dev\.') { 1 } else { 0 }
    Invoke-Wix "building the package" (@("build") + $common + @("-ext", $util, "-d", "SourceDir=$stage", "-d", "Actions=$actions") +
        $app + @("-d", "Ends=$ends", "dsl.wxs", "-o", $msi))
    # What is in the package itself, not in the folder it was made from.
    $wanted = @(Get-ChildItem $stage -Recurse -File | ForEach-Object { "$([IO.Path]::GetRelativePath($stage, $_.FullName)) $($_.Length)" })
    $packaged = @(Get-PackagedFiles $msi)
    $differ = @(Compare-Object $wanted $packaged | ForEach-Object {
        "$($_.InputObject) $(if ($_.SideIndicator -eq '=>') { 'only in the package' } else { 'missing from it' })"
    })
    if ($differ) { throw "the package's files are not those of the stage: $($differ -join ', ')" }
    Write-Host "the package has $($packaged.Count) files, all of the stage's"
    Set-Signature $msi
    Invoke-Wix "building setup.exe" (@("build") + $common + @("-ext", $bal, "-ext", $util, "-d", "MsiPath=$msi", "-d", "SetupUiDir=$screens",
        "-d", "WinFspMsi=$winfsp", "-d", "WinFspVersion=$($pin.version)", "bundle.wxs", "-o", $setup))
    if ($Certificate) {
        # The engine inside setup.exe runs by itself too, as the installed entry that repairs and
        # removes, so it has a signature of its own.
        $engine = Join-Path $out "engine.exe"
        Invoke-Wix "taking the engine out" @("burn", "detach", $setup, "-engine", $engine)
        Set-Signature $engine
        Invoke-Wix "putting the engine back" @("burn", "reattach", $setup, "-engine", $engine, "-o", $setup)
        Set-Signature $setup
    }
} finally { Pop-Location }
Write-Host "built $msi and $setup"
