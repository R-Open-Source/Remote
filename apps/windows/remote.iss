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
DefaultDirName={localappdata}\Programs\Remote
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
OutputBaseFilename=Remote-Windows-x64-Setup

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
