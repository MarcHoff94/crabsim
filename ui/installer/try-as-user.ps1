# What a person without admin rights does with the installer, from installing crabsim to removing it
# (spec issue 478, F12). try.ps1 starts it as such a person, in $Folder with both installers.
param([string]$Folder)
$ErrorActionPreference = "Stop"
Set-Location $Folder

# Started as another user, a program still gets the environment of who started it.
$me = [Security.Principal.WindowsIdentity]::GetCurrent()
$env:USERNAME = [Environment]::UserName
$env:USERPROFILE = (Get-ItemProperty "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\$($me.User)").ProfileImagePath
$env:HOMEPATH = $env:USERPROFILE.Substring(2)
$env:APPDATA = "$env:USERPROFILE\AppData\Roaming"
$env:LOCALAPPDATA = "$env:USERPROFILE\AppData\Local"
$env:TEMP = $env:TMP = "$env:LOCALAPPDATA\Temp"
$env:PSModulePath = "$PSHOME\Modules"
New-Item -ItemType Directory -Force $env:TEMP | Out-Null
"$env:USERNAME, with the folder $env:USERPROFILE"

$app = "$env:LOCALAPPDATA\Programs\crabsim"
$file = "$env:USERPROFILE\Documents\Seat line.crabsim"
$first, $next = Get-ChildItem "$Folder\crabsim-*-setup.exe" | Sort-Object { [version]($_.Name -split '-')[1] }

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class Hand {
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint what, int x, int y, uint data, UIntPtr extra);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr window, ref Point at);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    public struct Point { public int X, Y; }
}
"@
[Hand]::SetProcessDPIAware() | Out-Null

function Check([string]$what, [bool]$holds) {
    if (-not $holds) { Picture "failed"; throw "Not so: $what" }
    "ok: $what"
}
function Picture([string]$name) {
    $screen = [System.Windows.Forms.SystemInformation]::VirtualScreen
    $picture = New-Object System.Drawing.Bitmap $screen.Width, $screen.Height
    [System.Drawing.Graphics]::FromImage($picture).CopyFromScreen($screen.Location, [System.Drawing.Point]::Empty, $screen.Size)
    $picture.Save("$Folder\pictures\$name.png")
}
function Install([string]$installer, [string]$log) {
    $setup = Start-Process $installer "/VERYSILENT /SUPPRESSMSGBOXES /LOG=`"$Folder\$log.log`"" -PassThru -Wait
    Check "$(Split-Path -Leaf $installer) ends well" ($setup.ExitCode -eq 0)
}
function Windows { @(Get-Process crabsim-ui -ErrorAction Ignore) }
# Waits for crabsim's window with this title, and answers its process.
function Window([string]$title) {
    $began = Get-Date
    while (((Get-Date) - $began).TotalSeconds -lt 90) {
        $found = Windows | Where-Object MainWindowTitle -eq $title
        if ($found) {
            Write-Host "The window `"$title`" came after $([int]((Get-Date) - $began).TotalSeconds) s"
            return $found
        }
        Start-Sleep -Milliseconds 200
    }
    Picture "failed"
    throw "No window `"$title`" came, only: $((Windows).MainWindowTitle -join ', ')"
}
# Where a spot of the window's inside is on the screen.
function Spot($process, [int]$x, [int]$y) {
    $spot = New-Object Hand+Point
    $spot.X, $spot.Y = $x, $y
    [Hand]::ClientToScreen($process.MainWindowHandle, [ref]$spot) | Out-Null
    $spot
}
# Waits until the window shows something, which takes a few seconds without a graphics card. Longer,
# and it waits for the mouse rather than for its graphics.
function Wait-Drawn($process) {
    $began = Get-Date
    $pixel = New-Object System.Drawing.Bitmap 1, 1
    do {
        Start-Sleep -Milliseconds 200
        $spot = Spot $process 20 20
        [System.Drawing.Graphics]::FromImage($pixel).CopyFromScreen($spot.X, $spot.Y, 0, 0, $pixel.Size)
        $colour = $pixel.GetPixel(0, 0)
        $seconds = [math]::Round(((Get-Date) - $began).TotalSeconds, 1)
    } while ($colour.R + $colour.G + $colour.B -eq 0 -and $seconds -lt 60)
    Check "the window shows something soon, after $seconds s" ($seconds -lt 10)
    Start-Sleep 2
}
function Close-Window($process) {
    $process.CloseMainWindow() | Out-Null
    Check "the window closes when asked" ($process.WaitForExit(20000))
}
function Click($process, [int]$x, [int]$y) {
    [Hand]::SetForegroundWindow($process.MainWindowHandle) | Out-Null
    foreach ($aside in 3, 0) {
        $spot = Spot $process ($x - $aside) $y
        [Hand]::SetCursorPos($spot.X, $spot.Y) | Out-Null
        Start-Sleep -Milliseconds 300
    }
    [Hand]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 100
    [Hand]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
}
function Version-Installed { (Get-ItemProperty "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*" | Where-Object DisplayName -eq "crabsim").DisplayVersion }
function Hash([string]$path) { (Get-FileHash $path).Hash }
function Class([string]$key) { (Get-ItemProperty "HKCU:\Software\Classes\$key" -ErrorAction Ignore).'(default)' }

$admin = ([Security.Principal.WindowsPrincipal]$me).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
Check "$env:USERNAME has no admin rights" (-not $admin)

"--- Installing"
Install $first.FullName "install"
foreach ($part in "crabsim-ui.exe", "crabsim.exe", "crabsim-mcp.exe", "example.crabsim", "licences.html") {
    Check "$part is installed" (Test-Path "$app\$part")
}
Check "crabsim is in the start menu" (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\crabsim.lnk")
Check ".crabsim files are crabsim's" ((Class ".crabsim") -eq "crabsim.File" -and (Class "crabsim.File\shell\open\command") -like "*crabsim-ui.exe*")
Check "the programs have crabsim's version" ((Get-Item "$app\crabsim-ui.exe").VersionInfo.ProductVersion -like "$(($first.Name -split '-')[1])*")

"--- Starting without a file"
Start-Process "$app\crabsim-ui.exe"
$window = Window "crabsim"
Wait-Drawn $window
Picture "1-start-screen"
Close-Window $window

"--- Double-clicking a file"
New-Item -ItemType Directory -Force (Split-Path $file) | Out-Null
Copy-Item "$app\example.crabsim" $file
Invoke-Item $file
$window = Window "Seat line - crabsim"
Wait-Drawn $window
Picture "2-a-file-opened"
Invoke-Item $file
Start-Sleep 5
Check "a second double-click opens no second window" ((Windows).Count -eq 1)

Close-Window $window

"--- Updating from the window"
# As if a day went by since crabsim looked for a newer one, when it was first started.
$kept = "$env:LOCALAPPDATA\crabsim\window.json"
$remembered = Get-Content -Raw $kept | ConvertFrom-Json
Check "crabsim looked for a newer one when it started" ($remembered.updates.asked -gt 0)
$remembered.updates.asked = 0
[IO.File]::WriteAllText($kept, ($remembered | ConvertTo-Json -Depth 20))
$version = ($next.Name -split '-')[1]
$asset = @{ name = $next.Name; browser_download_url = "file:///$($next.FullName.Replace('\', '/'))"; size = $next.Length; digest = "sha256:$((Hash $next.FullName).ToLower())" }
@{ tag_name = "v$version"; html_url = "https://github.com/MarcHoff94/crabsim/releases"; assets = @($asset) } | ConvertTo-Json -Depth 4 | ForEach-Object { [IO.File]::WriteAllText("$Folder\latest.json", $_) }
Start-Process "$app\crabsim-ui.exe" "--updates `"file:///$($Folder.Replace('\', '/'))/latest.json`" `"$file`""
$window = Window "Seat line - crabsim"
Wait-Drawn $window
Picture "3-a-newer-one"
Click $window 300 72 # Download
Start-Sleep 5
Picture "4-downloaded"
Click $window 450 72 # Close and install
Check "the window closes to install it" ($window.WaitForExit(20000))
$keys = New-Object -ComObject WScript.Shell
$began = Get-Date
$page = 0
while (-not (Windows) -and ((Get-Date) - $began).TotalSeconds -lt 120) {
    Start-Sleep 2
    $setup = Get-Process "crabsim-*-setup*" -ErrorAction Ignore | Where-Object MainWindowTitle | Select-Object -First 1
    if ($setup -and $keys.AppActivate($setup.Id)) {
        Start-Sleep -Milliseconds 300
        $page += 1
        Picture "5-installer-$page"
        $keys.SendKeys("%i") # Install
        $keys.SendKeys("%f") # Finish
    }
}
$window = Window "Seat line - crabsim"
Wait-Drawn $window
Picture "6-opened-again"
Check "the newer one is installed" ((Version-Installed) -eq $version)

"--- Installing over the open window"
Install $next.FullName "update"
Check "the open window was closed for it" ($window.WaitForExit(1000))
Check "nothing is left beside the file" (@(Get-ChildItem (Split-Path $file) -Force | Where-Object Name -like "*Seat line*").Count -eq 1)
$listed = & "$app\crabsim.exe" runs --file $file
Check "the file still opens, with its results" ($LASTEXITCODE -eq 0 -and "$listed" -match "run-1")

"--- Removing it"
$before = Hash $file
$remove = Start-Process "$app\unins000.exe" "/VERYSILENT /SUPPRESSMSGBOXES" -PassThru -Wait
Check "removing ends well" ($remove.ExitCode -eq 0)
$began = Get-Date
while ((Test-Path $app) -and ((Get-Date) - $began).TotalSeconds -lt 20) { Start-Sleep -Milliseconds 200 }
Check "the programs are gone" (-not (Test-Path $app))
Check "nothing of .crabsim is left in the registry" (-not (Class ".crabsim") -and -not (Test-Path "HKCU:\Software\Classes\crabsim.File"))
Check "the user's file stays as it is" ((Hash $file) -eq $before)
Check "crabsim's home stays" (Test-Path "$env:LOCALAPPDATA\crabsim")
"All of it holds."
