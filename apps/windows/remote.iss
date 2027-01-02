#define ProductVersion GetEnv("REMOTE_SETUP_VERSION")
#define Payload GetEnv("REMOTE_SETUP_PAYLOAD")

[Setup]
AppId=R-Open-Source.Remote
AppName=Remote
AppVersion={#ProductVersion}
AppPublisher=R Open Source
AppPublisherURL=https://github.com/R-Open-Source
AppSupportURL=https://github.com/R-Open-Source/Remote/issues
AppUpdatesURL=https://github.com/R-Open-Source/Remote/releases
AppVerName=Remote {#ProductVersion}
UninstallDisplayName=Remote
VersionInfoVersion={#GetEnv("REMOTE_SETUP_FILE_VERSION")}
VersionInfoProductTextVersion={#ProductVersion}
VersionInfoDescription=Remote Setup
SetupIconFile=Remote.ico
UninstallDisplayIcon={app}\Remote.exe
; Only a verified previous app may bypass Inno's existing-directory warning.
#if VER >= EncodeVer(6, 7, 0)
UsePreviousAppDir=VerifiedPreviousRemote
#else
UsePreviousAppDir=no
#endif
DirExistsWarning=auto
AppendDefaultDirName=no
DefaultDirName={code:RemoteInstallDir}
DefaultGroupName=Remote
PrivilegesRequired=lowest
DisableProgramGroupPage=yes
DisableDirPage=no
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
Compression=lzma2
SolidCompression=yes
OutputDir={#GetEnv("REMOTE_SETUP_OUTPUT")}
OutputBaseFilename=Remote-Online-windows-x86_64-Setup

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "zh_CN"; MessagesFile: "inno\ChineseSimplified.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#Payload}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{userprograms}\Remote"; Filename: "{app}\Remote.exe"; WorkingDir: "{app}"
Name: "{userdesktop}\Remote"; Filename: "{app}\Remote.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\Remote.exe"; Description: "{cm:LaunchProgram,Remote}"; Flags: postinstall nowait skipifsilent

[Code]
const
  UninstallPath = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\R-Open-Source.';

var
  BrowseClick, NextClick: TNotifyEvent;

function InstalledDir(const Product: String): String;
var
  Key, Folder: String;
begin
  Result := '';
  Key := UninstallPath + Product + '_is1';
  if not RegQueryStringValue(HKCU64, Key, 'InstallLocation', Folder) then
    if not RegQueryStringValue(HKCU32, Key, 'InstallLocation', Folder) then Exit;
  Folder := RemoveBackslashUnlessRoot(Folder);
  { Never follow an uninstall record to a UNC share or a relative directory. }
  if (Length(Folder) > 3) and (Copy(Folder, 2, 2) = ':\') and
     FileExists(AddBackslash(Folder) + Product + '.exe') then
    Result := Folder;
end;

#if VER >= EncodeVer(6, 7, 0)
function VerifiedPreviousRemote: Boolean;
var
  Folder, Previous: String;
begin
  Result := False;
  Folder := InstalledDir('Remote');
  if Folder = '' then Exit;
  if RegQueryStringValue(HKCU, UninstallPath + 'Remote_is1', 'Inno Setup: App Path', Previous) then
    Result := CompareText(RemoveBackslashUnlessRoot(Previous), Folder) = 0;
end;
#endif

function SharedRoot(const Product: String): String;
var
  Folder: String;
begin
  Result := '';
  Folder := InstalledDir(Product);
  if Folder = '' then Exit;
  Folder := ExtractFileDir(Folder);
  if CompareText(ExtractFileName(Folder), 'ROpenSource') = 0 then
    Result := Folder;
end;

function RemoteInstallDir(Param: String): String;
var
  Programs, Shared, RimeRoot, RiftRoot: String;
begin
  Result := InstalledDir('Remote');
  if Result <> '' then Exit;
  Programs := ExpandConstant('{localappdata}\Programs');
  Shared := Programs + '\ROpenSource';
  RimeRoot := SharedRoot('Rime');
  RiftRoot := SharedRoot('Rift');
  { A real Remote installation takes precedence over a sibling's preference. }
  Result := Shared + '\Remote';
  if FileExists(Result + '\Remote.exe') then Exit;
  Result := Programs + '\Remote';
  if FileExists(Result + '\Remote.exe') then Exit;
  if (RimeRoot <> '') and FileExists(RimeRoot + '\Remote\Remote.exe') then
    Shared := RimeRoot
  else if (RiftRoot <> '') and FileExists(RiftRoot + '\Remote\Remote.exe') then
    Shared := RiftRoot
  else if RimeRoot <> '' then Shared := RimeRoot
  else if RiftRoot <> '' then Shared := RiftRoot;
  Result := Shared + '\Remote';
end;

procedure ResolveDestination;
var
  Folder, Parent: String;
begin
  Folder := Trim(WizardForm.DirEdit.Text);
  if Folder = '' then Exit;
  StringChangeEx(Folder, '/', '\', True);
  Folder := RemoveBackslashUnlessRoot(Folder);
  if CompareText(Folder, RemoteInstallDir('')) = 0 then Exit;
  { Browse may select the suite, the product, or a parent directory. }
  if CompareText(ExtractFileName(Folder), 'Remote') = 0 then
    Folder := ExtractFileDir(Folder);
  Parent := ExtractFileDir(Folder);
  if (CompareText(ExtractFileName(Parent), 'ROpenSource') = 0) and
     ((CompareText(ExtractFileName(Folder), 'Rift') = 0) or
      (CompareText(ExtractFileName(Folder), 'Rime') = 0)) then
    Folder := Parent;
  if CompareText(ExtractFileName(Folder), 'ROpenSource') <> 0 then
    Folder := AddBackslash(Folder) + 'ROpenSource';
  WizardForm.DirEdit.Text := AddBackslash(Folder) + 'Remote';
end;

procedure BrowseDestination(Sender: TObject);
begin
  BrowseClick(Sender);
  ResolveDestination;
end;

procedure ContinueSetup(Sender: TObject);
begin
  { Inno checks the directory BEFORE dispatching the script NextButtonClick
    event. Resolve typed paths before calling the native button handler. }
  if WizardForm.CurPageID = wpSelectDir then ResolveDestination;
  NextClick(Sender);
end;

procedure InitializeWizard;
begin
  BrowseClick := WizardForm.DirBrowseButton.OnClick;
  WizardForm.DirBrowseButton.OnClick := @BrowseDestination;
  NextClick := WizardForm.NextButton.OnClick;
  WizardForm.NextButton.OnClick := @ContinueSetup;
  ResolveDestination;
end;
