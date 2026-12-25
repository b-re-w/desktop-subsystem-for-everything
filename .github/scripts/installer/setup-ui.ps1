# Drives setup.exe's window in the installer test: finds its controls through UI Automation,
# presses its buttons and takes pictures of it. Dot-source it:
#
#   . .github/scripts/installer/setup-ui.ps1

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, WindowsBase, System.Windows.Forms, System.Drawing

$script:Auto = [System.Windows.Automation.AutomationElement]
$script:Scope = [System.Windows.Automation.TreeScope]

function Find-SetupWindow {
    $condition = New-Object System.Windows.Automation.PropertyCondition($Auto::AutomationIdProperty, 'SetupWindow')
    $Auto::RootElement.FindFirst($Scope::Children, $condition)
}

# Waits until the window shows the control with this automation id (and, with -Enabled, until it
# can be pressed). Returns the control.
function Wait-SetupControl([string]$Id, [int]$Seconds = 60, [switch]$Enabled) {
    $condition = New-Object System.Windows.Automation.PropertyCondition($Auto::AutomationIdProperty, $Id)
    $deadline = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $deadline) {
        $window = Find-SetupWindow
        if ($window) {
            $control = $window.FindFirst($Scope::Descendants, $condition)
            if ($control -and -not $control.Current.IsOffscreen -and (-not $Enabled -or $control.Current.IsEnabled)) {
                return $control
            }
        }
        Start-Sleep -Milliseconds 250
    }
    Show-Desktop "timeout-$Id"
    throw "setup.exe did not show $Id within $Seconds seconds"
}

# Says what is on the screen: the top-level windows and a picture of the whole screen.
function Show-Desktop([string]$Name) {
    $Auto::RootElement.FindAll($Scope::Children, [System.Windows.Automation.Condition]::TrueCondition) | ForEach-Object {
        $process = Get-Process -Id $_.Current.ProcessId -ErrorAction SilentlyContinue
        Write-Host ("window '{0}' id '{1}' process {2}" -f $_.Current.Name, $_.Current.AutomationId, $process.ProcessName)
    }
    Get-Process | Where-Object { $_.ProcessName -match 'setup' } | ForEach-Object { Write-Host "process $($_.ProcessName) $($_.Id)" }
    New-Item -ItemType Directory -Force screens | Out-Null
    $screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bitmap = New-Object System.Drawing.Bitmap $screen.Width, $screen.Height
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $graphics.CopyFromScreen($screen.Location, [System.Drawing.Point]::Empty, $screen.Size)
    $bitmap.Save("$PWD\screens\$Name.png")
    $graphics.Dispose()
    $bitmap.Dispose()
}

function Invoke-SetupButton([string]$Id, [int]$Seconds = 60) {
    $button = Wait-SetupControl $Id -Seconds $Seconds -Enabled
    $button.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
}

function Get-SetupText([string]$Id) {
    (Wait-SetupControl $Id).Current.Name
}

# Saves a picture of the window.
function Save-SetupScreen([string]$Path) {
    $window = Find-SetupWindow
    if (-not $window) { throw "no setup window to take a picture of" }
    $place = $window.Current.BoundingRectangle
    $bitmap = New-Object System.Drawing.Bitmap ([int]$place.Width), ([int]$place.Height)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $graphics.CopyFromScreen([int]$place.X, [int]$place.Y, 0, 0, $bitmap.Size)
    $bitmap.Save($Path)
    $graphics.Dispose()
    $bitmap.Dispose()
}

# Apps use the light (1) or the dark (0) theme. setup.exe reads it when it starts.
function Set-AppTheme([switch]$Dark) {
    $key = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
    if (-not (Test-Path $key)) { New-Item -Path $key -Force | Out-Null }
    Set-ItemProperty -Path $key -Name AppsUseLightTheme -Value ([int](-not $Dark)) -Type DWord
}

function Wait-SetupExit($Process, [int]$Seconds = 120) {
    if (-not $Process.WaitForExit($Seconds * 1000)) { throw "setup.exe did not finish within $Seconds seconds" }
    $Process.ExitCode
}

# Some runner images open Windows' first sign-in privacy screen over the whole desktop. It is
# closed and kept from coming back.
function Close-PrivacyExperience {
    $key = 'HKCU:\Software\Policies\Microsoft\Windows\OOBE'
    New-Item -Path $key -Force | Out-Null
    Set-ItemProperty -Path $key -Name DisablePrivacyExperience -Value 1 -Type DWord
    Get-Process UserOOBEBroker, WWAHost -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
}
