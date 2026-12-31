; Compiler : ISCC installer\rustoff.iss (après `cargo build --release`)
#define Version GetVersionNumbersString("..\target\release\rustoff.exe")
#define Short Copy(Version, 1, RPos(".", Version) - 1)

[Setup]
AppId={{6D0B6C0E-3B0F-4C57-9E0B-5B7C5A2E91D4}
AppName=Rustoff
AppVersion={#Short}
AppVerName=Rustoff {#Short}
AppPublisher=mathisadv-cpu
AppPublisherURL=https://github.com/mathisadv-cpu/rustoff
AppSupportURL=https://github.com/mathisadv-cpu/rustoff/issues
VersionInfoVersion={#Version}
DefaultDirName={autopf}\Rustoff
DisableProgramGroupPage=yes
DisableDirPage=auto
; Installe pour l'utilisateur courant, sans demander de droits administrateur.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog commandline
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
LicenseFile=..\LICENSE
OutputDir=..\dist
OutputBaseFilename=Rustoff-setup
SetupIconFile=..\assets\rustoff.ico
UninstallDisplayIcon={app}\rustoff.exe
UninstallDisplayName=Rustoff
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=force

[Languages]
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\target\release\rustoff.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Rustoff"; Filename: "{app}\rustoff.exe"
Name: "{autodesktop}\Rustoff"; Filename: "{app}\rustoff.exe"; Tasks: desktopicon

[Registry]
; Retire le lancement au démarrage si l'utilisateur l'avait activé dans Rustoff.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "Rustoff"; Flags: uninsdeletevalue dontcreatekey

[Run]
Filename: "{app}\rustoff.exe"; Description: "{cm:LaunchProgram,Rustoff}"; Flags: nowait postinstall skipifsilent
; Après une mise à jour automatique, Rustoff revient comme il était.
Filename: "{app}\rustoff.exe"; Parameters: "{code:RelaunchArgs}"; Flags: nowait; Check: Relaunch

[UninstallRun]
Filename: "{sys}\taskkill.exe"; Parameters: "/f /im rustoff.exe"; Flags: runhidden; RunOnceId: "StopRustoff"

[UninstallDelete]
Type: filesandordirs; Name: "{localappdata}\Rustoff\update"

[Code]
function Relaunch: Boolean;
begin
  Result := ExpandConstant('{param:relaunch|}') <> '';
end;

function RelaunchArgs(Param: String): String;
begin
  Result := '--relaunch';
  if ExpandConstant('{param:relaunch|}') = 'tray' then
    Result := Result + ' --tray';
end;
