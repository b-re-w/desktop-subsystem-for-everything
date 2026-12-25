# Fetches the pinned source of Microsoft Detours (MIT) into .scratch/detours of this checkout.
# The build script of this package compiles it from there; nothing of it is kept in git.
$ErrorActionPreference = 'Stop'

$revision = '8ec477064c39a260fb6d9916c3e602168e63c0a4'
$root = (Resolve-Path "$PSScriptRoot/../../../../../..").Path
$folder = Join-Path $root '.scratch/detours'

if (-not (Test-Path "$folder/.git")) { git init -q $folder }
git -C $folder fetch -q --depth 1 https://github.com/microsoft/Detours $revision
if ($LASTEXITCODE -ne 0) { throw "Detours could not be fetched" }
git -C $folder checkout -q --detach $revision
if ($LASTEXITCODE -ne 0) { throw "Detours has no revision $revision" }
Write-Host "Detours $revision is in $folder"
