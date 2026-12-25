#ifndef AppVersion
  #error "AppVersion define is required"
#endif
#ifndef AppNumericVersion
  #define AppNumericVersion "1.7.12.0"
#endif
#ifndef AppArch
  #define AppArch "x86_64"
#endif
#ifndef BinaryPath
  #error "BinaryPath define is required"
#endif
#ifndef RepoRoot
  #define RepoRoot "..\.."
#endif
#ifndef OutputDir
  #define OutputDir "dist"
#endif
#ifndef OutputBaseFilename
  #define OutputBaseFilename "Pawsh-" + AppVersion + "-windows-" + AppArch + "-setup"
#endif

[Setup]
AppId={{B3C7F8E2-4D91-4A6F-8E3B-9F2C6D1A5B7E}
AppName=Pawsh
AppVersion={#AppVersion}
AppVerName=Pawsh {#AppVersion}
AppPublisher=Pawsh Contributors
AppPublisherURL=https://pawsh.larou.io
AppSupportURL=https://github.com/laolarou726/Pawsh/issues
AppUpdatesURL=https://github.com/laolarou726/Pawsh/releases
VersionInfoVersion={#AppNumericVersion}
VersionInfoProductName=Pawsh
VersionInfoProductVersion={#AppVersion}
VersionInfoDescription=Pawsh GPU Terminal Emulator & Pure-Rust SSH Client
DefaultDirName={autopf}\Pawsh
DefaultGroupName=Pawsh
AllowNoIcons=yes
LicenseFile={#RepoRoot}\LICENSE
SetupIconFile={#RepoRoot}\assets\icons\windows\pawsh.ico
UninstallDisplayIcon={app}\pawsh.exe
UninstallDisplayName=Pawsh ({#AppArch})
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBaseFilename}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog commandline
ChangesEnvironment=yes
DisableProgramGroupPage=auto
#if AppArch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "chinesesimplified"; MessagesFile: "compiler:Default.isl,ChineseSimplified.isl"

[CustomMessages]
english.SystemIntegrationGroup=System integration:
english.AddToPathTask=Add Pawsh to PATH (run 'pawsh' from any terminal)
english.ExplorerContextMenuTask=Add 'Open in Pawsh here' to Windows Explorer context menu
english.OpenInPawshHere=Open in Pawsh here
chinesesimplified.SystemIntegrationGroup=系统集成：
chinesesimplified.AddToPathTask=将 Pawsh 添加到 PATH（可在任意终端运行 'pawsh'）
chinesesimplified.ExplorerContextMenuTask=在 Windows 资源管理器右键菜单中添加“在此处用 Pawsh 打开”
chinesesimplified.OpenInPawshHere=在此处用 Pawsh 打开

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "addtopath"; Description: "{cm:AddToPathTask}"; GroupDescription: "{cm:SystemIntegrationGroup}"
Name: "contextmenu"; Description: "{cm:ExplorerContextMenuTask}"; GroupDescription: "{cm:SystemIntegrationGroup}"

[Files]
Source: "{#BinaryPath}"; DestDir: "{app}"; DestName: "pawsh.exe"; Flags: ignoreversion
Source: "{#RepoRoot}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#RepoRoot}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#RepoRoot}\README_CN.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Pawsh"; Filename: "{app}\pawsh.exe"; Comment: "Pawsh GPU Terminal Emulator"; AppUserModelID: "dev.pawsh.terminal"
Name: "{autodesktop}\Pawsh"; Filename: "{app}\pawsh.exe"; Tasks: desktopicon; Comment: "Pawsh GPU Terminal Emulator"; AppUserModelID: "dev.pawsh.terminal"

[Registry]
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\pawsh.exe"; ValueType: string; ValueName: ""; ValueData: "{app}\pawsh.exe"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\pawsh.exe"; ValueType: string; ValueName: "Path"; ValueData: "{app}"; Flags: uninsdeletekey

; Windows Explorer context menu integration ("Open in Pawsh here" -> "{app}\pawsh.exe" --cwd "%V")
Root: HKCU; Subkey: "Software\Classes\Directory\shell\Pawsh"; ValueType: string; ValueName: ""; ValueData: "{cm:OpenInPawshHere}"; Tasks: contextmenu; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Directory\shell\Pawsh"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\pawsh.exe"",0"; Tasks: contextmenu; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Directory\shell\Pawsh\command"; ValueType: string; ValueName: ""; ValueData: """{app}\pawsh.exe"" --cwd ""%V"""; Tasks: contextmenu; Flags: uninsdeletekey

; Windows Explorer folder background context menu integration
Root: HKCU; Subkey: "Software\Classes\Directory\Background\shell\Pawsh"; ValueType: string; ValueName: ""; ValueData: "{cm:OpenInPawshHere}"; Tasks: contextmenu; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Directory\Background\shell\Pawsh"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\pawsh.exe"",0"; Tasks: contextmenu; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Directory\Background\shell\Pawsh\command"; ValueType: string; ValueName: ""; ValueData: """{app}\pawsh.exe"" --cwd ""%V"""; Tasks: contextmenu; Flags: uninsdeletekey

; Windows Explorer drive icon context menu integration (e.g. right-click C: / E: in This PC)
Root: HKCU; Subkey: "Software\Classes\Drive\shell\Pawsh"; ValueType: string; ValueName: ""; ValueData: "{cm:OpenInPawshHere}"; Tasks: contextmenu; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Drive\shell\Pawsh"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\pawsh.exe"",0"; Tasks: contextmenu; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Drive\shell\Pawsh\command"; ValueType: string; ValueName: ""; ValueData: """{app}\pawsh.exe"" --cwd ""%V"""; Tasks: contextmenu; Flags: uninsdeletekey

[Run]
Filename: "{app}\pawsh.exe"; Description: "{cm:LaunchProgram,Pawsh}"; Flags: nowait postinstall skipifsilent

[Code]
function EnvRootKey: Integer;
begin
  if IsAdminInstallMode then
    Result := HKEY_LOCAL_MACHINE
  else
    Result := HKEY_CURRENT_USER;
end;

function EnvSubKey: string;
begin
  if IsAdminInstallMode then
    Result := 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment'
  else
    Result := 'Environment';
end;

function NormalizePathEntry(const Value: string): string;
var
  S: string;
begin
  S := Trim(Value);
  while (Length(S) > 3) and (S[Length(S)] = '\') do
    Delete(S, Length(S), 1);
  Result := Lowercase(S);
end;

function NeedsAddPath(const Dir: string): Boolean;
var
  CurrentPath, Entry, Target: string;
  SepPos: Integer;
begin
  Result := True;
  Target := NormalizePathEntry(Dir);
  if not RegQueryStringValue(EnvRootKey, EnvSubKey, 'Path', CurrentPath) then
    Exit;

  while Length(CurrentPath) > 0 do
  begin
    SepPos := Pos(';', CurrentPath);
    if SepPos > 0 then
    begin
      Entry := Copy(CurrentPath, 1, SepPos - 1);
      Delete(CurrentPath, 1, SepPos);
    end
    else
    begin
      Entry := CurrentPath;
      CurrentPath := '';
    end;

    if NormalizePathEntry(Entry) = Target then
    begin
      Result := False;
      Exit;
    end;
  end;
end;

procedure EnvAddPath(const Dir: string);
var
  CurrentPath, NewPath: string;
begin
  if not NeedsAddPath(Dir) then
    Exit;

  if not RegQueryStringValue(EnvRootKey, EnvSubKey, 'Path', CurrentPath) then
    CurrentPath := '';

  if CurrentPath = '' then
    NewPath := Dir
  else if CurrentPath[Length(CurrentPath)] = ';' then
    NewPath := CurrentPath + Dir
  else
    NewPath := CurrentPath + ';' + Dir;

  RegWriteExpandStringValue(EnvRootKey, EnvSubKey, 'Path', NewPath);
end;

procedure EnvRemovePath(const Dir: string);
var
  CurrentPath, NewPath, Entry, Target: string;
  SepPos: Integer;
  Changed: Boolean;
begin
  if not RegQueryStringValue(EnvRootKey, EnvSubKey, 'Path', CurrentPath) then
    Exit;

  Target := NormalizePathEntry(Dir);
  NewPath := '';
  Changed := False;

  while Length(CurrentPath) > 0 do
  begin
    SepPos := Pos(';', CurrentPath);
    if SepPos > 0 then
    begin
      Entry := Copy(CurrentPath, 1, SepPos - 1);
      Delete(CurrentPath, 1, SepPos);
    end
    else
    begin
      Entry := CurrentPath;
      CurrentPath := '';
    end;

    if NormalizePathEntry(Entry) = Target then
      Changed := True
    else if Entry <> '' then
    begin
      if NewPath <> '' then
        NewPath := NewPath + ';';
      NewPath := NewPath + Entry;
    end;
  end;

  if Changed then
    RegWriteExpandStringValue(EnvRootKey, EnvSubKey, 'Path', NewPath);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('addtopath') then
    EnvAddPath(ExpandConstant('{app}'));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    EnvRemovePath(ExpandConstant('{app}'));
end;
