; Necromant — printing for the Canon LBP-810 on Windows 10/11.
; Installs the capsule, puts a shortcut on the desktop and in the Start menu,
; registers the autostart entry on the installed copy and offers to run it.

#define AppName "Necromant"
#define AppVersion "0.13.10"
#define AppExe "lbp810-capsule.exe"

[Setup]
AppId={{7C1F4E6A-3B2D-4A85-9C11-5E0B7A9D2F31}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher=Necromant
DefaultDirName={localappdata}\Programs\Necromant
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
; Installed for the person, not for the machine: no administrator prompt at all.
; The printer itself still asks for rights once, when the person presses the
; setup button inside the program.
PrivilegesRequired=lowest
OutputDir=Output
OutputBaseFilename=Necromant-Setup-{#AppVersion}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayIcon={app}\{#AppExe}
LicenseFile=LICENSE.txt

[Languages]
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "..\app\target\release\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{group}\{cm:UninstallProgram,{#AppName}}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Run]
; The autostart entry must point at the installed copy, not at the build folder.
Filename: "{app}\{#AppExe}"; Parameters: "--autostart on"; Flags: runhidden waituntilterminated
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{cmd}"; Parameters: "/c reg delete ""HKCU\Software\Microsoft\Windows\CurrentVersion\Run"" /v Necromant-LBP810 /f"; Flags: runhidden waituntilterminated; RunOnceId: "RemoveAutostart"

[UninstallDelete]
Type: filesandordirs; Name: "{app}"
