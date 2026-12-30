; crabsim's installer for Windows (ADR 0049, spec issue 478, F12), made by build.ps1 with Inno Setup.
; For the user alone, without admin rights. It takes nothing away that is the user's: their crabsim
; files, and crabsim's home in their local application data with settings, libraries and agents.

#ifndef Version
  #error Run build.ps1, which gives the version and what goes in
#endif

[Setup]
; Never change it: Windows knows an installed crabsim by it, and an update replaces that one.
AppId={{77B0C9AA-3E2B-420D-B338-D6294802E677}
AppName=crabsim
AppVersion={#Version}
AppVerName=crabsim {#Version}
AppPublisher=crabsim
AppPublisherURL=https://github.com/MarcHoff94/crabsim
AppSupportURL=https://github.com/MarcHoff94/crabsim/issues
AppUpdatesURL=https://github.com/MarcHoff94/crabsim/releases
VersionInfoVersion={#Version}
PrivilegesRequired=lowest
DefaultDirName={autopf}\crabsim
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
ChangesAssociations=yes
; Lists the crabsim windows and agents' crabsim-mcp that are open, and offers to close them.
CloseApplications=yes
RestartApplications=no
SetupIconFile=..\logo\crabsim.ico
UninstallDisplayIcon={app}\crabsim-ui.exe
UninstallDisplayName=crabsim
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
OutputDir={#Output}
OutputBaseFilename=crabsim-{#Version}-setup

[Messages]
UninstalledAll=crabsim was removed. Your crabsim files stay where they are.%n%nSo does what crabsim kept for you, in %LOCALAPPDATA%\crabsim: settings, libraries, safety copies and the agents it installed. Delete that folder if you don't need them any more.

[Tasks]
Name: desktopicon; Description: "Put crabsim on the desktop"; Flags: unchecked

[Files]
Source: "{#Programs}\crabsim-ui.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Programs}\crabsim.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Programs}\crabsim-mcp.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Made}\example.crabsim"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Made}\licences.html"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\crabsim"; Filename: "{app}\crabsim-ui.exe"
Name: "{autodesktop}\crabsim"; Filename: "{app}\crabsim-ui.exe"; Tasks: desktopicon

[Registry]
Root: HKA; Subkey: "Software\Classes\.crabsim"; ValueType: string; ValueData: "crabsim.File"; Flags: uninsdeletevalue uninsdeletekeyifempty
Root: HKA; Subkey: "Software\Classes\.crabsim\OpenWithProgids"; ValueType: string; ValueName: "crabsim.File"; ValueData: ""; Flags: uninsdeletevalue uninsdeletekeyifempty
Root: HKA; Subkey: "Software\Classes\crabsim.File"; ValueType: string; ValueData: "crabsim file"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\crabsim.File\DefaultIcon"; ValueType: string; ValueData: "{app}\crabsim-ui.exe,0"
Root: HKA; Subkey: "Software\Classes\crabsim.File\shell\open\command"; ValueType: string; ValueData: """{app}\crabsim-ui.exe"" ""%1"""

[Run]
Filename: "{app}\crabsim-ui.exe"; Parameters: "{code:FileToOpen}"; Description: "Open crabsim"; Flags: postinstall nowait skipifsilent

[Code]
{ An update started from crabsim names the file that was open with /OPEN=, which opens again. }
function FileToOpen(Param: String): String;
begin
  Result := ExpandConstant('{param:OPEN}');
  if Result <> '' then
    Result := '"' + Result + '"';
end;

{ An update keeps what was chosen when crabsim was first installed. }
function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := (PageID = wpSelectTasks) and
    RegKeyExists(HKA, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{77B0C9AA-3E2B-420D-B338-D6294802E677}_is1');
end;
