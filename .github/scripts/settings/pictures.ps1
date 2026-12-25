# Opens the settings app of Windows with two made-up distributions, and takes pictures of its list
# and of a distribution's page. It fails when the app ends or shows no window.
#
#   powershell pictures.ps1 <folder with DsxSettings.exe> <folder of the pictures>
param([Parameter(Mandatory)][string]$App, [Parameter(Mandatory)][string]$Pictures)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing, System.Windows.Forms, UIAutomationClient, UIAutomationTypes

# The app is in a folder of its own below dsl's, as it is installed.
$folder = Join-Path $env:RUNNER_TEMP 'dsx-settings'
New-Item -ItemType Directory -Force $folder, $Pictures | Out-Null
Copy-Item -Recurse -Force $App (Join-Path $folder 'settings')
Copy-Item (Join-Path $PSScriptRoot 'two.json') $folder
Add-Type -OutputType ConsoleApplication -OutputAssembly (Join-Path $folder 'dsl.exe') -TypeDefinition @'
using System;
using System.IO;
static class Dsl
{
    static void Main()
    {
        string own = AppDomain.CurrentDomain.BaseDirectory;
        Console.WriteLine(File.ReadAllText(Path.Combine(own, "two.json")).Trim());
        Console.Out.Flush();
        while (Console.Read() >= 0) { }
    }
}
'@

function Save-Picture($name) {
    $screen = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bitmap = New-Object Drawing.Bitmap $screen.Width, $screen.Height
    [Drawing.Graphics]::FromImage($bitmap).CopyFromScreen($screen.Location, [Drawing.Point]::Empty, $screen.Size)
    $bitmap.Save((Join-Path $Pictures $name))
}

$process = Start-Process -PassThru (Join-Path $folder 'settings\DsxSettings.exe')
$automation = [Windows.Automation.AutomationElement]
$own = New-Object Windows.Automation.PropertyCondition $automation::ProcessIdProperty, $process.Id
$button = New-Object Windows.Automation.PropertyCondition $automation::ControlTypeProperty, ([Windows.Automation.ControlType]::Button)
$row = $null
for ($try = 0; -not $row -and $try -lt 60; $try++) {
    Start-Sleep -Seconds 1
    if ($process.HasExited) { throw "the app ended with code $($process.ExitCode)" }
    $window = $automation::RootElement.FindFirst('Children', $own)
    if ($window) {
        $row = $window.FindAll('Descendants', $button) | Where-Object { $_.Current.Name -like 'Ubuntu 24.04*' } | Select-Object -First 1
    }
}
if (-not $row) { Save-Picture 'failed.png'; throw 'the app shows no distribution' }
Save-Picture 'list.png'
$row.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
Start-Sleep -Seconds 3
if ($process.HasExited) { throw "the app ended with code $($process.ExitCode)" }
Save-Picture 'page.png'
$process.CloseMainWindow() | Out-Null
if (-not $process.WaitForExit(20000)) { $process.Kill(); throw 'the app did not end when its window closed' }
