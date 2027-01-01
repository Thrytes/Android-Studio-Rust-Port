; Rust Studio Windows Installer (Inno Setup 6)
; Pre-release unsigned testing build for internal team members.
; Driven by packaging\installer.ps1 which populates {#StageDir}.

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef StageDir
  #define StageDir "..\target\installer-stage"
#endif
#ifndef OutputDir
  #define OutputDir "D:\BACKUPS\RUST-STUDIO-PORTABLE"
#endif
#ifndef OutputBase
  #define OutputBase "RustStudio-Setup-" + AppVersion
#endif
#ifndef RepoRoot
  #define RepoRoot ".."
#endif

[Setup]
AppId={{8D6B4F43-2E4D-4F27-9A1D-6C2B9E0E7F10}
AppName=Rust Studio
AppVersion={#AppVersion}
AppVerName=Rust Studio {#AppVersion} (Team Preview)
AppPublisher=Rust Studio Team
AppSupportURL=https://github.com/Thrytes/Android-Studio-Rust-Port
DefaultDirName={localappdata}\Programs\Rust Studio
DefaultGroupName=Rust Studio
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBase}
SetupIconFile={#RepoRoot}\assets\branding\rust-studio.ico
UninstallDisplayIcon={app}\rust-studio.exe
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
CloseApplications=yes
RestartApplications=no
ChangesEnvironment=yes
ShowLanguageDialog=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &Desktop shortcut"; GroupDescription: "Shortcuts:"
Name: "addtopath"; Description: "Add rstudio.exe CLI to user PATH (for terminal & MCP)"; GroupDescription: "Integration:"

[Files]
; Core IDE binaries & docs
Source: "{#StageDir}\app\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
; Pre-installed native plugin executables (%APPDATA%\RustStudio\tools\bin\)
Source: "{#StageDir}\tools\bin\*"; DestDir: "{userappdata}\RustStudio\tools\bin"; Flags: ignoreversion
; Pre-installed native plugin manifests (%APPDATA%\RustStudio\plugins\<id>\plugin.toml)
Source: "{#StageDir}\plugins\*"; DestDir: "{userappdata}\RustStudio\plugins"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\Rust Studio"; Filename: "{app}\rust-studio.exe"; IconFilename: "{app}\rust-studio.exe"
Name: "{group}\Uninstall Rust Studio"; Filename: "{uninstallexe}"
Name: "{userdesktop}\Rust Studio"; Filename: "{app}\rust-studio.exe"; IconFilename: "{app}\rust-studio.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\rust-studio.exe"; Description: "Launch Rust Studio"; Flags: nowait postinstall skipifsilent

[Code]
const
  EnvKey = 'Environment';

procedure AddToUserPath(Dir: string);
var
  Paths: string;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, EnvKey, 'Path', Paths) then
    Paths := '';
  if Pos(';' + Uppercase(Dir) + ';', ';' + Uppercase(Paths) + ';') > 0 then
    Exit;
  if (Paths <> '') and (Paths[Length(Paths)] <> ';') then
    Paths := Paths + ';';
  Paths := Paths + Dir;
  RegWriteExpandStringValue(HKEY_CURRENT_USER, EnvKey, 'Path', Paths);
end;

procedure RemoveFromUserPath(Dir: string);
var
  Paths, UpperPaths, Target: string;
  P: Integer;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, EnvKey, 'Path', Paths) then
    Exit;
  UpperPaths := ';' + Uppercase(Paths) + ';';
  Target := ';' + Uppercase(Dir) + ';';
  P := Pos(Target, UpperPaths);
  if P > 0 then
  begin
    if P = 1 then
      Delete(Paths, 1, Length(Dir) + 1)
    else
      Delete(Paths, P - 1, Length(Dir) + 1);
    while (Paths <> '') and (Paths[Length(Paths)] = ';') do
      Delete(Paths, Length(Paths), 1);
    RegWriteExpandStringValue(HKEY_CURRENT_USER, EnvKey, 'Path', Paths);
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('addtopath') then
    AddToUserPath(ExpandConstant('{app}'));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    RemoveFromUserPath(ExpandConstant('{app}'));
end;
