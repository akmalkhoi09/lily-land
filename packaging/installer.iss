#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

[Setup]
AppId={{B5E7D28E-9C41-4A1F-8E3B-6D2F94A1E7C2}}
AppName=Lily-Land
AppVersion={#AppVersion}
AppPublisher=Lily-Land
AppPublisherURL=https://github.com/akmalkhoi09/lily-land
AppSupportURL=https://github.com/akmalkhoi09/lily-land/issues
DefaultDirName={localappdata}\Programs\Lily-Land
DefaultGroupName=Lily-Land
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=Lily-Land-Setup-v{#AppVersion}
SetupIconFile=assets\lily-land.ico
UninstallDisplayIcon={app}\lily-land.exe
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes

[Tasks]
Name: "desktopicon"; Description: "Buat pintasan di Desktop"; Flags: unchecked
Name: "autostart"; Description: "Jalankan otomatis saat Windows dimulai"

[Files]
Source: "..\target\release\lily-land.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "AppxManifest.xml"; DestDir: "{app}\packaging"; Flags: ignoreversion
Source: "Daftar-Notifikasi.cmd"; DestDir: "{app}\packaging"; Flags: ignoreversion
Source: "register-sparse-package.ps1"; DestDir: "{app}\packaging"; Flags: ignoreversion
Source: "assets\StoreLogo.png"; DestDir: "{app}\packaging\assets"; Flags: ignoreversion
Source: "assets\Square44x44Logo.png"; DestDir: "{app}\packaging\assets"; Flags: ignoreversion
Source: "assets\Square150x150Logo.png"; DestDir: "{app}\packaging\assets"; Flags: ignoreversion
Source: "assets\lily-land.ico"; DestDir: "{app}\packaging\assets"; Flags: ignoreversion

[Icons]
Name: "{group}\Lily-Land"; Filename: "{app}\lily-land.exe"
Name: "{group}\Pulihkan Taskbar Windows"; Filename: "{app}\lily-land.exe"; Parameters: "--restore-taskbar"
Name: "{group}\Daftar Notifikasi Windows"; Filename: "{app}\packaging\Daftar-Notifikasi.cmd"
Name: "{userdesktop}\Lily-Land"; Filename: "{app}\lily-land.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "LilyLand"; ValueData: """{app}\lily-land.exe"" --minimized"; Flags: uninsdeletevalue; Tasks: autostart

[Run]
Filename: "{app}\lily-land.exe"; Description: "Jalankan Lily-Land sekarang"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "taskkill.exe"; Parameters: "/F /IM lily-land.exe"; Flags: runhidden; RunOnceId: "StopLilyLand"
Filename: "{app}\lily-land.exe"; Parameters: "--restore-taskbar"; Flags: runhidden; RunOnceId: "RestoreTaskbar"

[Code]
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
begin
  Exec('taskkill.exe', '/F /IM lily-land.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Result := '';
end;
