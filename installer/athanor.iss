; Build with build-windows-release.ps1. Only the bootstrap belongs to Inno;
; the CLI owns releases, recovery, activation and the data-preserving uninstall.
#define HouseRoot "{localappdata}\Athanor"
#define Shell "{sys}\WindowsPowerShell\v1.0\powershell.exe"
#define ConsoleArgs "-NoLogo -NoProfile -ExecutionPolicy RemoteSigned -File"

[Setup]
AppId=Solarisael.Athanor.CleanCore
AppName=The Athanor
AppVersion={#ReleaseVersion}
DefaultDirName={localappdata}\Programs\Athanor
DefaultGroupName=The Athanor
DisableDirPage=yes
DisableProgramGroupPage=yes
UsePreviousAppDir=no
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
WizardStyle=modern
SetupMutex=Solarisael.Athanor.Setup
CloseApplications=no
RestartApplications=no
AllowCancelDuringInstall=no
UninstallDisplayIcon={app}\athanor.exe
Compression=lzma2
SolidCompression=yes

[Files]
Source: "{#BundleDir}\*"; DestDir: "{tmp}\bundle"; Flags: ignoreversion recursesubdirs deleteafterinstall
Source: "{#BundleDir}\bin\athanor.exe"; DestDir: "{app}"; Flags: ignoreversion; BeforeInstall: ActivateRelease
Source: "{#BundleDir}\..\windows-console.ps1"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\1 - Athanor Host"; Filename: "{#Shell}"; Parameters: "{#ConsoleArgs} ""{app}\windows-console.ps1"" host"; WorkingDir: "{app}"
Name: "{group}\2 - Pulse Server"; Filename: "{#Shell}"; Parameters: "{#ConsoleArgs} ""{app}\windows-console.ps1"" pulse"; WorkingDir: "{app}"
Name: "{group}\3 - Open Pulse"; Filename: "http://127.0.0.1:4175/"
Name: "{group}\Athanor Doctor"; Filename: "{#Shell}"; Parameters: "{#ConsoleArgs} ""{app}\windows-console.ps1"" doctor"; WorkingDir: "{app}"
Name: "{group}\Change service URLs"; Filename: "{#Shell}"; Parameters: "{#ConsoleArgs} ""{app}\windows-console.ps1"" configure"; WorkingDir: "{app}"
Name: "{group}\Athanor Data"; Filename: "{#HouseRoot}"

[Registry]
Root: HKCU; Subkey: "Software\Solarisael\Athanor\CleanCore"; Flags: uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Solarisael\Athanor\CleanCore"; ValueName: "Bearer"; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Solarisael\Athanor\CleanCore"; ValueName: "Services"; Flags: uninsdeletevalue

[Run]
Filename: "{#Shell}"; Parameters: "{#ConsoleArgs} ""{app}\windows-console.ps1"" host"; WorkingDir: "{app}"; Description: "Start Athanor Host in a console"; Flags: postinstall nowait skipifsilent
Filename: "{#Shell}"; Parameters: "{#ConsoleArgs} ""{app}\windows-console.ps1"" pulse"; WorkingDir: "{app}"; Description: "Start Pulse Server in a separate console"; Flags: postinstall nowait skipifsilent

[Messages]
FinishedLabel=Start Host and Pulse Server and leave both consoles open. Once both are listening, choose Open Pulse in the Start menu. Press Ctrl+C in each console to stop. Your data stays in %LOCALAPPDATA%\Athanor when you uninstall.

[Code]
var
  Storage: TInputOptionWizardPage;
  Upgrading: Boolean;

procedure InitializeWizard;
begin
  Upgrading := FileExists(ExpandConstant('{#HouseRoot}\current'));
  Storage := CreateInputOptionPage(wpWelcome, 'Choose your storage',
    'Host and Pulse run as your Windows user, not as services.',
    'Vault works immediately. For PostgreSQL, prepare the Athanor schema and run PostgreSQL and NATS JetStream separately. Host will ask for their private connection URLs on first launch.',
    True, False);
  Storage.Add('Vault - local files, no services required');
  Storage.Add('PostgreSQL - use my existing services');
  Storage.SelectedValueIndex := 0;
end;

function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := Upgrading and (PageID = Storage.ID);
end;

function UpdateReadyMemo(Space, NewLine, MemoUserInfoInfo, MemoDirInfo,
  MemoTypeInfo, MemoComponentsInfo, MemoGroupInfo, MemoTasksInfo: String): String;
begin
  if Upgrading then
    Result := 'Update the existing House without changing storage. Stop both consoles first.'
  else if Storage.SelectedValueIndex = 1 then
    Result := 'Use your existing PostgreSQL and NATS JetStream services.'
  else
    Result := 'Store your House in a local Vault.';

  Result := Result + NewLine + NewLine + 'House data: ' + ExpandConstant('{#HouseRoot}') +
    NewLine + 'Setup will not install or stop any Windows services.';
end;

function RunCli(Arguments: String): Boolean;
var
  Code: Integer;
  Directory: String;
begin
  if IsUninstaller then
    Directory := ExpandConstant('{app}')
  else
    Directory := ExpandConstant('{tmp}\bundle\bin');

  Result := Exec(Directory + '\athanor.exe', Arguments,
    Directory, SW_HIDE, ewWaitUntilTerminated, Code);
  if Result then Result := Code = 0;
end;

procedure ActivateRelease;
var
  Command, Bundle, Root: String;
begin
  Bundle := ' --bundle "' + ExpandConstant('{tmp}\bundle') + '"';
  Root := ' --root "' + ExpandConstant('{#HouseRoot}') + '"';

  if not RunCli('manifest verify' + Bundle) then
    RaiseException('The release failed integrity checks. Download a fresh installer.');

  if Upgrading then
    Command := 'update'
  else if Storage.SelectedValueIndex = 1 then
    Command := 'install --mode postgres'
  else
    Command := 'install --mode vault';

  if not RunCli(Command + Root + Bundle) then
    RaiseException('Athanor could not activate this release. Check the version and close any running consoles before retrying.');
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep <> usUninstall then Exit;
  if not RunCli('uninstall --root "' + ExpandConstant('{#HouseRoot}') + '"') then
  begin
    SuppressibleMsgBox('Athanor could not deactivate the release. Close both consoles and run Athanor Doctor.', mbError, MB_OK, IDOK);
    Abort;
  end;
end;
