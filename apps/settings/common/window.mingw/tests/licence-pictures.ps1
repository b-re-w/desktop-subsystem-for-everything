# Opens the licence screen of a settings app and takes pictures of it: the list, a large work with its makers, its
# texts, a search and the smallest window, in the light and the dark theme. It fails when the app ends, when a
# screen does not open, and when a licence is not there to its last line. Without a desktop it cannot run.
#
#   powershell licence-pictures.ps1 -App <the app's .exe> -Pictures <folder> [-Arguments <words>] [-Languages en,ko]
#
# The app is started on the page that has the card of the licences, which -Arguments names where it is not the first.
param(
    [Parameter(Mandatory)][string]$App,
    [Parameter(Mandatory)][string]$Pictures,
    [string[]]$Arguments = @(),
    [string[]]$Languages = @('ko', 'en')
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing, System.Windows.Forms, UIAutomationClient, UIAutomationTypes
Add-Type -Namespace Licences -Name Windows -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
[DllImport("user32.dll")] public static extern bool MoveWindow(System.IntPtr window, int x, int y, int width, int height, bool repaint);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(System.IntPtr window);
'@
[Licences.Windows]::SetProcessDPIAware() | Out-Null
New-Item -ItemType Directory -Force $Pictures | Out-Null

$Auto = [Windows.Automation.AutomationElement]
$Types = [Windows.Automation.ControlType]

function Save-Window($window, $name) {
    Start-Sleep -Milliseconds 700
    $at = $window.Current.BoundingRectangle
    $bitmap = New-Object Drawing.Bitmap ([int]$at.Width), ([int]$at.Height)
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    $graphics.CopyFromScreen([int]$at.X, [int]$at.Y, 0, 0, $bitmap.Size)
    $bitmap.Save((Join-Path $Pictures "$name.png"))
    $graphics.Dispose(); $bitmap.Dispose()
}

# The part of the window with an automation id or of a kind, once it is there.
function Wait-For($window, $property, $value, $what) {
    $wanted = New-Object Windows.Automation.PropertyCondition $property, $value
    for ($try = 0; $try -lt 60; $try++) {
        if ($process.HasExited) { throw "the app ended with code $($process.ExitCode) before $what was there" }
        $found = $window.FindFirst('Descendants', $wanted)
        if ($found) { return $found }
        Start-Sleep -Milliseconds 500
    }
    Save-Window $window 'failed'
    foreach ($one in $window.FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition)) {
        Write-Host ('{0} "{1}" {2}' -f $one.Current.ControlType.ProgrammaticName, $one.Current.Name, $one.Current.AutomationId)
    }
    throw "the window has no $what"
}
function Press($element) { $element.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke(); Start-Sleep -Milliseconds 700 }
function Get-Works($window) {
    $list = Wait-For $window $Auto::AutomationIdProperty 'Works' 'list of works'
    @($list.FindAll('Children', (New-Object Windows.Automation.PropertyCondition $Auto::ControlTypeProperty, $Types::ListItem)))
}
function Scroll-To($window, $percent) {
    (Wait-For $window $Auto::AutomationIdProperty 'WorkScroller' 'page of a work').GetCurrentPattern([Windows.Automation.ScrollPattern]::Pattern).SetScrollPercent(-1, $percent)
}

$themes = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize'
New-Item -Force $themes -ErrorAction SilentlyContinue | Out-Null
foreach ($language in $Languages) {
    foreach ($theme in 'light', 'dark') {
        Set-ItemProperty $themes AppsUseLightTheme ([int]($theme -eq 'light')) -Type DWord
        $process = Start-Process $App -ArgumentList ($Arguments + '--lang', $language) -PassThru
        $window = $null
        for ($try = 0; -not $window -and $try -lt 90; $try++) {
            Start-Sleep -Seconds 1
            if ($process.HasExited) { throw "the app ended with code $($process.ExitCode)" }
            $window = $Auto::RootElement.FindFirst('Children', (New-Object Windows.Automation.PropertyCondition $Auto::ProcessIdProperty, $process.Id))
        }
        if (-not $window) { throw 'the app showed no window' }
        $handle = [IntPtr]$window.Current.NativeWindowHandle
        [Licences.Windows]::SetForegroundWindow($handle) | Out-Null
        $name = "licences-$language-$theme"

        $card = Wait-For $window $Auto::AutomationIdProperty 'LicencesCard' 'card of the licences'
        Press $card
        $works = Get-Works $window
        if ($works.Count -lt 3) { throw "the list shows $($works.Count) works" }
        Save-Window $window "$name-list"

        # The first work is a large one, under the GPL where the product has a kernel.
        Write-Host "opening $($works[0].Current.Name)"
        Press $works[0]
        Save-Window $window "$name-work"
        $texts = @($window.FindAll('Descendants', (New-Object Windows.Automation.PropertyCondition $Auto::ControlTypeProperty, $Types::Edit)) |
            ForEach-Object { $_.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).Current.Value })
        $longest = $texts | Sort-Object Length | Select-Object -Last 1
        if ($longest.Length -lt 1000) { throw 'the work is shown without its licence' }
        if ($longest -match 'GNU GENERAL PUBLIC LICENSE' -and $longest -notmatch 'END OF TERMS AND CONDITIONS') { throw 'the licence is cut' }
        Scroll-To $window 35
        Save-Window $window "$name-text"
        Press (Wait-For $window $Auto::AutomationIdProperty 'BackButton' 'way back')

        (Wait-For $window $Auto::AutomationIdProperty 'SearchBox' 'search box').GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).SetValue('mit')
        Start-Sleep -Milliseconds 700
        if ((Get-Works $window).Count -lt 1) { throw 'the search for mit finds nothing' }
        Save-Window $window "$name-search"
        (Wait-For $window $Auto::AutomationIdProperty 'SearchBox' 'search box').GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).SetValue('')

        # As small as the window gets, which is also how much of it a screen at 200 % has room for.
        [Licences.Windows]::MoveWindow($handle, 0, 0, 640, 480, $true) | Out-Null
        Save-Window $window "$name-small"

        Press (Wait-For $window $Auto::AutomationIdProperty 'BackButton' 'way back')
        Wait-For $window $Auto::AutomationIdProperty 'LicencesCard' 'card of the licences' | Out-Null
        if ($window.FindFirst('Descendants', (New-Object Windows.Automation.PropertyCondition $Auto::AutomationIdProperty, 'Works'))) { throw 'the list stayed after its page was left' }
        $process.CloseMainWindow() | Out-Null
        if (-not $process.WaitForExit(20000)) { $process.Kill(); throw 'the app did not end when its window closed' }
    }
}
Set-ItemProperty $themes AppsUseLightTheme 1 -Type DWord
