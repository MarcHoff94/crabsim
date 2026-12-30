# Tries two versions of the installer as a person without admin rights, on a machine that is thrown
# away afterwards, as GitHub's are: it adds a Windows user. Needs admin rights itself.
param([string]$First, [string]$Next, [string]$Results)
$ErrorActionPreference = "Stop"
if (-not $env:GITHUB_ACTIONS) { throw "It adds a user to this computer. Run it only on one that is thrown away afterwards." }
$folder = "C:\Users\Public\crabsim-trial"
New-Item -ItemType Directory -Force "$folder\pictures" | Out-Null
Copy-Item $First, $Next, "$PSScriptRoot\try-as-user.ps1" $folder
icacls $folder /grant "*S-1-5-32-545:(OI)(CI)M" | Out-Null

$password = "Aa1!" + [guid]::NewGuid().ToString("N").Substring(0, 16)
New-LocalUser "planner" -Password (ConvertTo-SecureString $password -AsPlainText -Force) | Out-Null
Add-LocalGroupMember -SID "S-1-5-32-545" -Member "planner"
$who = New-Object System.Management.Automation.PSCredential "planner", (ConvertTo-SecureString $password -AsPlainText -Force)

$powershell = "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe"
$told = "$folder\told.txt"
$wrong = "$folder\wrong.txt"
$run = Start-Process $powershell "-WindowStyle Hidden -NoProfile -ExecutionPolicy Bypass -File `"$folder\try-as-user.ps1`" `"$folder`"" -Credential $who -LoadUserProfile -WorkingDirectory $folder -RedirectStandardOutput $told -RedirectStandardError $wrong -PassThru
$ended = $run.WaitForExit(600000)
Get-Content $told, $wrong
New-Item -ItemType Directory -Force $Results | Out-Null
Copy-Item "$folder\pictures\*", "$folder\*.log" $Results -ErrorAction Ignore
if (-not $ended) { throw "It didn't end within ten minutes" }
if (-not (Select-String -Quiet "All of it holds" $told)) { throw "Something doesn't hold: see above" }
