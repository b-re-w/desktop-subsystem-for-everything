# Builds the driver of the guest's system disk, dswdisk.sys, with Windows' own driver kit, and signs it for a guest in
# test-signing mode:
#
#   pwsh subsystems/dsw/guest/disk/build.ps1 -Out <folder>
#
# The certificate is made for this one build. Its key is in no store of this computer, in a file only while the tool signs
# with it, and gone when the build is done. With the driver comes the certificate alone (dswdisk.cer), which holds no secret.
param(
    [Parameter(Mandatory)] [string] $Out,
    # The version of the kit, when it is not to be the newest that is there.
    [string] $Kit
)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$Out = (Resolve-Path $Out).Path

function Invoke-Tool([string] $tool, [string[]] $words) {
    & $tool @words
    if ($LASTEXITCODE -ne 0) { throw "$(Split-Path $tool -Leaf) ended with $LASTEXITCODE" }
}

$kits = "${env:ProgramFiles(x86)}\Windows Kits\10"
if (-not $Kit) {
    $Kit = Get-ChildItem "$kits\Include" -Directory |
        Where-Object { Test-Path "$($_.FullName)\km\storport.h" } |
        Sort-Object { [version] $_.Name } | Select-Object -Last 1 -ExpandProperty Name
}
if (-not $Kit) { throw "no driver kit (WDK) is in $kits" }
$where = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$found = & $where -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $found) { throw 'no Visual C++ compiler is on this computer' }
$tools = Get-ChildItem "$found\VC\Tools\MSVC" -Directory | Sort-Object { [version] $_.Name } | Select-Object -Last 1
$bin = "$($tools.FullName)\bin\Hostx64\x64"
$kitBin = "$kits\bin\$Kit\x64"
Write-Host "the driver kit $Kit and the compiler $($tools.Name)"

# The kit's own C headers come first: those of the compiler are for programs.
$include = @('km\crt', 'km', 'shared', 'um' | ForEach-Object { "$kits\Include\$Kit\$_" }) + "$($tools.FullName)\include"
$include = $include | Where-Object { Test-Path $_ } | ForEach-Object { "/I$_" }
$compile = '/nologo', '/c', '/kernel', '/W4', '/WX', '/wd4201', '/wd4214', '/wd4324', '/O1', '/GS', '/guard:cf', '/Zi', "/Fd$Out\compiled.pdb",
    '/D_AMD64_', '/DAMD64', '/D_WIN64', '/DNTDDI_VERSION=0x0A000000', '/D_WIN32_WINNT=0x0A00', '/DDEPRECATE_DDK_FUNCTIONS=1'
Invoke-Tool "$bin\cl.exe" ($compile + $include + "/Fo$Out\disk.obj" + "$here\disk.c")
Invoke-Tool "$bin\ml64.exe" ('/nologo', '/c', "/Fo$Out\ask.obj", "$here\ask.asm")
Invoke-Tool "$kitBin\rc.exe" ('/nologo', "/i$kits\Include\$Kit\um", "/i$kits\Include\$Kit\shared", "/fo$Out\disk.res", "$here\disk.rc")
$libraries = "$kits\Lib\$Kit\km\x64"
Invoke-Tool "$bin\link.exe" (
    '/nologo', '/DRIVER', '/SUBSYSTEM:NATIVE,10.00', '/MACHINE:X64', '/NODEFAULTLIB', '/ENTRY:GsDriverEntry',
    '/WX', '/OPT:REF', '/OPT:ICF', '/guard:cf', '/DEBUG', '/PDBALTPATH:dswdisk.pdb', '/RELEASE',
    "/PDB:$Out\dswdisk.pdb", "/OUT:$Out\dswdisk.sys", "$Out\disk.obj", "$Out\ask.obj", "$Out\disk.res",
    "/LIBPATH:$libraries", 'BufferOverflowFastFailK.lib', 'ntoskrnl.lib', 'hal.lib', 'storport.lib')

# The tool takes the key from a file or a store. The file is there for the one call, under a password that is new and that
# only this process knows.
$key = [Security.Cryptography.RSA]::Create(3072)
$ask = [Security.Cryptography.X509Certificates.CertificateRequest]::new(
    'CN=DSX test signing (made for one build)', $key,
    [Security.Cryptography.HashAlgorithmName]::SHA256, [Security.Cryptography.RSASignaturePadding]::Pkcs1)
$forCode = [Security.Cryptography.OidCollection]::new()
[void] $forCode.Add([Security.Cryptography.Oid]::new('1.3.6.1.5.5.7.3.3'))
$ask.CertificateExtensions.Add(
    [Security.Cryptography.X509Certificates.X509EnhancedKeyUsageExtension]::new($forCode, $true))
$certificate = $ask.CreateSelfSigned([DateTimeOffset]::UtcNow.AddDays(-1), [DateTimeOffset]::UtcNow.AddYears(5))
$password = [Convert]::ToHexString([Security.Cryptography.RandomNumberGenerator]::GetBytes(24))
$file = "$Out\$([Guid]::NewGuid()).pfx"
try {
    [IO.File]::WriteAllBytes($file, $certificate.Export('Pfx', $password))
    Invoke-Tool "$kitBin\signtool.exe" ('sign', '/q', '/fd', 'SHA256', '/f', $file, '/p', $password, "$Out\dswdisk.sys")
} finally {
    Remove-Item $file -Force -ErrorAction SilentlyContinue
}
[IO.File]::WriteAllBytes("$Out\dswdisk.cer", $certificate.Export('Cert'))
Remove-Item "$Out\disk.obj", "$Out\ask.obj", "$Out\disk.res", "$Out\compiled.pdb" -ErrorAction SilentlyContinue
"$Out\dswdisk.sys"
