# Writes the licences of everything that is merged into a settings app: NOTICE.txt, and beside it the list
# that the licence screen shows (licences.json and licence-texts.gz; licences/listing.py says what they
# are). It fails when one of the packages ships no licence, and when one of them has no purpose below.
#
#   notice.ps1 -Output <file> -WpfUi <its source> -Packages <folder>[;<folder>...] [-Product <name>] [-App <name>]
#              [-Repository <address>]
param(
    [Parameter(Mandatory)][string]$Output,
    [Parameter(Mandatory)][string]$WpfUi,
    [Parameter(Mandatory)][string]$Packages,
    [string]$Product = 'DSX Settings is a part of Desktop Subsystem for Everything',
    [string]$App = 'DsxSettings.exe',
    [string]$Repository = 'https://github.com/thisisthepy/desktop-subsystem-for-everything'
)
$ErrorActionPreference = 'Stop'

# The names of what has each text, in the order they were found.
$texts = [ordered]@{}
function Read-Text($file) { [IO.File]::ReadAllText($file).Replace("`r`n", "`n").Trim() }
function Add-Text($name, $file, $text = (Read-Text $file)) {
    if (-not $texts.Contains($text)) { $texts[$text] = New-Object Collections.Generic.List[string] }
    if (-not $texts[$text].Contains($name)) { $texts[$text].Add($name) }
}

# The works of the list. Every one of these libraries is under the MIT licence.
$works = New-Object Collections.Generic.List[object]
$purposes = [IO.File]::ReadAllText("$PSScriptRoot\..\licences\purposes.json") | ConvertFrom-Json
function Add-Work($name, $version, $purpose, $page, $source, $files, $group = 'part', $of = '', $changes = '') {
    if (-not $purposes.$purpose) { throw "purposes.json has no $purpose" }
    # Whose it is, as its licence says. What it has of others is their own, and stands in the texts.
    $holders = @($files[0][1] -split "`n" | ForEach-Object { $_.Trim() } | Where-Object { $_ -cmatch '^Copyright ' })
    if (-not $holders) { throw "the licence of $name names nobody" }
    $work = [ordered]@{ id = "settings:$name"; name = $name }
    if ($version) { $work.version = $version }
    $work.group = $group
    if ($of) { $work.of = "settings:$of" }
    $work.licence = 'MIT'
    $work.licence_name = 'MIT License'
    $work.holders = $holders
    $work.purpose = $purposes.$purpose
    $work.page = $page
    $work.source = $source
    if ($changes) { $work.changes = $changes }
    $work.texts = $files
    $works.Add($work)
}

$license = Read-Text "$WpfUi\LICENSE"
Add-Text 'WPF UI (https://github.com/lepoco/wpfui)' '' $license
Add-Work 'WPF UI' '3.0.5' 'window' 'https://wpfui.lepo.co' 'https://github.com/lepoco/wpfui/tree/3.0.5' @(, @('LICENSE', $license)) 'foundation' '' `
    "$Repository/blob/develop/apps/settings/common/window.mingw/WpfUi/fetch-wpf-ui.ps1"
# What WPF UI took from others. Its folder also has the licence of a font that it only names and
# that Windows itself has.
$taken = [ordered]@{
    'Fluent System Icons' = 'icons', 'https://github.com/microsoft/fluentui-system-icons'
    'Microsoft.Ui.Xaml' = 'window', 'https://github.com/microsoft/microsoft-ui-xaml'
    'VirtualizingWrapPanel' = 'window', 'https://github.com/sbaeumlisberger/VirtualizingWrapPanel'
    'Windows Presentation Foundation' = 'window', 'https://github.com/dotnet/wpf'
}
foreach ($part in $taken.Keys) {
    $name = "License - $part.txt"
    $text = Read-Text "$WpfUi\src\Wpf.Ui\$name"
    Add-Text "$part, in WPF UI" '' $text
    Add-Work $part '' $taken[$part][0] $taken[$part][1] 'https://github.com/lepoco/wpfui/tree/3.0.5/src/Wpf.Ui' @(, @($name, $text))
}
# PolySharp's package names its licence, which is the same MIT text, and ships no copy of it.
$mit = $license -replace '(?m)^Copyright .*$', 'Copyright (c) 2022 Sergio Pedri'
Add-Text 'PolySharp (https://github.com/Sergio0694/PolySharp)' '' $mit
Add-Work 'PolySharp' '1.15.0' 'compiler' 'https://github.com/Sergio0694/PolySharp' 'https://github.com/Sergio0694/PolySharp/tree/1.15.0' @(, @('LICENSE', $mit))
foreach ($folder in $Packages.Split(';') | Where-Object { $_ } | Sort-Object -Unique) {
    $version = Split-Path -Leaf $folder
    $id = Split-Path -Leaf (Split-Path $folder)
    $name = "$id $version"
    # The name as the package writes it, where its folder is there to say it.
    $spec = @(Get-ChildItem $folder -Filter *.nuspec -ErrorAction SilentlyContinue)
    if ($spec) { $id = ([xml][IO.File]::ReadAllText($spec[0].FullName)).package.metadata.id }
    $own = Read-Text "$folder\LICENSE.TXT"
    Add-Text $name '' $own
    $files = New-Object Collections.Generic.List[object]
    $files.Add(@('LICENSE.TXT', $own))
    $others = "$folder\THIRD-PARTY-NOTICES.TXT"
    if (Test-Path -LiteralPath $others) {
        Add-Text "What $name has of others" $others
        $files.Add(@('THIRD-PARTY-NOTICES.TXT', (Read-Text $others)))
    }
    Add-Work $id $version 'window-data' "https://www.nuget.org/packages/$id/$version" 'https://github.com/dotnet/runtime' $files
}

$line = '=' * 80
$parts = foreach ($text in $texts.Keys) { "$line`n$($texts[$text] -join "`n")`n$line`n`n$text`n" }
$first = "$Product, under the Apache License 2.0.`n" +
    "These are the licences of the libraries in $App.`n"
$all = (@($first) + $parts) -join "`n"
[IO.File]::WriteAllText($Output, $all.Replace("`n", "`r`n"), (New-Object Text.UTF8Encoding $true))

# --- The list: the texts one gzip member after another, each once, and where each of them is.
$folder = Split-Path $Output
$places = New-Object 'Collections.Generic.Dictionary[string,object]'
$packed = New-Object IO.MemoryStream
foreach ($work in $works) {
    $work.texts = @(foreach ($file in $work.texts) {
        if (-not $places.ContainsKey($file[1])) {
            $at = $packed.Length
            $bytes = (New-Object Text.UTF8Encoding $false).GetBytes($file[1] + "`n`n")
            $zip = New-Object IO.Compression.GZipStream $packed, ([IO.Compression.CompressionMode]::Compress), $true
            $zip.Write($bytes, 0, $bytes.Length)
            $zip.Dispose()
            $places[$file[1]] = @($at, ($packed.Length - $at))
        }
        [ordered]@{ title = $file[0]; at = $places[$file[1]][0]; size = $places[$file[1]][1] }
    })
}
[IO.File]::WriteAllBytes((Join-Path $folder 'licence-texts.gz'), $packed.ToArray())
$list = [ordered]@{ format = 1; product = 'Settings'; works = $works.ToArray() }
[IO.File]::WriteAllText((Join-Path $folder 'licences.json'), ($list | ConvertTo-Json -Depth 8), (New-Object Text.UTF8Encoding $false))
