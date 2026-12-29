#ifndef ProductVersion
  #error Run tools\build-installer.ps1 after tools\package-release.ps1
#endif

[Setup]
AppId={{8D6B5F2E-3A7C-4F10-9B24-7C1D42E6A910}
AppName=Shutterpane
AppVersion={#ProductVersion}
AppPublisher=Marino Linic
AppPublisherURL=https://marinolinic.github.io/tools-shutterpane/
AppSupportURL=https://github.com/MarinoLinic/tools-shutterpane/issues
AppUpdatesURL=https://github.com/MarinoLinic/tools-shutterpane/releases
VersionInfoCompany=Marino Linic
VersionInfoProductName=Shutterpane
VersionInfoDescription=Shutterpane Setup
VersionInfoVersion={#ProductVersion}.0
MinVersion=10.0.19041
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\Shutterpane
DisableProgramGroupPage=yes
AllowNoIcons=yes
WizardStyle=modern
SetupIconFile=..\screen-tools.ico
UninstallDisplayName=Shutterpane
UninstallDisplayIcon={app}\Shutterpane.exe
ChangesEnvironment=yes
RestartApplications=no
Compression=lzma2/max
SolidCompression=yes
OutputDir=..\dist
OutputBaseFilename=Shutterpane-Setup-{#ProductVersion}-x64

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; Flags: unchecked
Name: "startup"; Description: "Start Shutterpane in the system tray at sign-in (Print Screen hotkey)"
Name: "claimprtsc"; Description: "Disable Windows Snipping Tool on Print Screen so Shutterpane claims the key"
Name: "addpath"; Description: "Add the screen CLI (bin\) to your user PATH"; Flags: unchecked

[InstallDelete]
Type: files; Name: "{userstartup}\Shutterpane.lnk"

[UninstallDelete]
Type: files; Name: "{userstartup}\Shutterpane.lnk"

[Files]
Source: "..\dist\Shutterpane-{#ProductVersion}-windows-x64\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Shutterpane"; Filename: "{app}\Shutterpane.exe"; IconFilename: "{app}\Shutterpane.ico"; Comment: "Shutterpane screenshots, live markup, and screen recording"; Check: not WizardNoIcons
Name: "{autodesktop}\Shutterpane"; Filename: "{app}\Shutterpane.exe"; IconFilename: "{app}\Shutterpane.ico"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Shutterpane"; ValueData: """{app}\Shutterpane.exe"" --tray"; Flags: uninsdeletevalue; Tasks: startup
Root: HKCU; Subkey: "Control Panel\Keyboard"; ValueType: dword; ValueName: "PrintScreenKeyForSnippingEnabled"; ValueData: 0; Tasks: claimprtsc

[Run]
Filename: "{app}\Shutterpane.exe"; Parameters: "--tray"; WorkingDir: "{app}"; Tasks: startup; Flags: nowait skipifsilent

[Code]
const
  SP_WM_CLOSE = $0010;
  SP_WM_SETTINGCHANGE = $001A;
  SP_HWND_BROADCAST = $FFFF;

function FindWindowW(lpClassName, lpWindowName: String): HWND;
  external 'FindWindowW@user32.dll stdcall';
function PostMessageW(hWnd: HWND; Msg: Cardinal; wParam: LongInt; lParam: LongInt): Boolean;
  external 'PostMessageW@user32.dll stdcall';

procedure CloseRunningTray();
var
  TrayHwnd: HWND;
  Elapsed: Integer;
begin
  TrayHwnd := FindWindowW('ShutterpaneTrayWindowClass', 'Shutterpane Tray');
  if TrayHwnd <> 0 then
  begin
    PostMessageW(TrayHwnd, SP_WM_CLOSE, 0, 0);
    Elapsed := 0;
    while (Elapsed < 1500) do
    begin
      Sleep(100);
      Elapsed := Elapsed + 100;
      if FindWindowW('ShutterpaneTrayWindowClass', 'Shutterpane Tray') = 0 then
        Break;
    end;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  CloseRunningTray();
  Result := '';
end;

function InitializeUninstall(): Boolean;
begin
  CloseRunningTray();
  Result := True;
end;

function NeedsAddPath(Param: String): Boolean;
var
  OrigPath: String;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', OrigPath) then
  begin
    Result := True;
    Exit;
  end;
  Result := Pos(';' + UpperCase(Param) + ';', ';' + UpperCase(OrigPath) + ';') = 0;
end;

procedure AddToUserPath(Dir: String);
var
  OrigPath: String;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', OrigPath) then
    OrigPath := '';
  if NeedsAddPath(Dir) then
  begin
    if (OrigPath <> '') and (OrigPath[Length(OrigPath)] <> ';') then
      OrigPath := OrigPath + ';';
    OrigPath := OrigPath + Dir;
    RegWriteExpandStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', OrigPath);
    PostMessageW(SP_HWND_BROADCAST, SP_WM_SETTINGCHANGE, 0, 0);
  end;
end;

procedure RemoveFromUserPath(Dir: String);
var
  OrigPath, Target, NewPath, Part: String;
  P: Integer;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', OrigPath) then
    Exit;
  Target := UpperCase(Dir);
  NewPath := '';
  while OrigPath <> '' do
  begin
    P := Pos(';', OrigPath);
    if P = 0 then
    begin
      Part := OrigPath;
      OrigPath := '';
    end
    else
    begin
      Part := Copy(OrigPath, 1, P - 1);
      OrigPath := Copy(OrigPath, P + 1, Length(OrigPath));
    end;
    if (Part <> '') and (UpperCase(Part) <> Target) then
    begin
      if NewPath <> '' then
        NewPath := NewPath + ';';
      NewPath := NewPath + Part;
    end;
  end;
  RegWriteExpandStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', NewPath);
  PostMessageW(SP_HWND_BROADCAST, SP_WM_SETTINGCHANGE, 0, 0);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('addpath') then
    AddToUserPath(ExpandConstant('{app}\bin'));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    RemoveFromUserPath(ExpandConstant('{app}\bin'));
end;
