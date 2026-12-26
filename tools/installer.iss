; The installer: iscc /DMyVer=<version> /DMyExe=<path to weyrdrgb.exe> tools\installer.iss  (tools/package.py runs it)
; WeyrdRGB goes into Program Files, always: its light service and its elevated steps run from there, and no
; other program of the user can change the files. "Update" asks for permission (rust/src/update.rs). The extras are installed from their authors by Windows Package Manager, only when ticked.

#ifndef MyVer
  #error Pass the version: /DMyVer=1.2.3
#endif
#ifndef MyExe
  #define MyExe "..\rust\target\release\weyrdrgb.exe"
#endif

[Setup]
; the same id finds the installed copy again (rust/src/adopt.rs knows it too)
AppId=WeyrdRGB
AppName=WeyrdRGB
AppVersion={#MyVer}
AppVerName=WeyrdRGB {#MyVer}
AppPublisher=WeyrdRGB contributors
AppPublisherURL=https://github.com/pfchrono/WeyrdRGB
AppUpdatesURL=https://github.com/pfchrono/WeyrdRGB/releases
VersionInfoVersion={#MyVer}
PrivilegesRequired=admin
DefaultDirName={commonpf64}\WeyrdRGB
UsePreviousAppDir=no
DisableProgramGroupPage=yes
DisableDirPage=yes
; the user's own folders are touched only by the app, run as that user, and when uninstalling
UsedUserAreasWarning=no
LicenseFile=..\LICENSE
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
AppMutex=Local\WeyrdRGBSingleton
SetupIconFile=..\assets\app.ico
UninstallDisplayIcon={app}\WeyrdRGB.exe
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
OutputDir=..
OutputBaseFilename=WeyrdRGB-{#MyVer}-setup

[Files]
Source: "{#MyExe}"; DestDir: "{app}"; DestName: "WeyrdRGB.exe"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\THIRD_PARTY.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\docs\licenses\LGPL-2.1.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\web\OFL-Onest.txt"; DestDir: "{app}"; Flags: ignoreversion

[Tasks]
Name: autostart; Description: "Start WeyrdRGB with Windows"; Flags: checkedonce
Name: desktop; Description: "Desktop shortcut"; Flags: unchecked
Name: webview; Description: "Microsoft Edge WebView2 Runtime (needed for the window)"; GroupDescription: "Missing on this PC, downloaded from their authors:"; Check: NeedWebView
Name: pawnio; Description: "PawnIO driver by namazso: for lights on Corsair memory. It lets programs run as administrator reach hardware directly"; GroupDescription: "Missing on this PC, downloaded from their authors:"; Flags: unchecked; Check: NeedPawnIO
Name: openrgb; Description: "OpenRGB: only for brands WeyrdRGB has no driver for yet"; GroupDescription: "Missing on this PC, downloaded from their authors:"; Flags: unchecked; Check: NeedOpenRGB

[Icons]
Name: "{autoprograms}\WeyrdRGB"; Filename: "{app}\WeyrdRGB.exe"
Name: "{autodesktop}\WeyrdRGB"; Filename: "{app}\WeyrdRGB.exe"; Tasks: desktop

[Run]
; as the user, not the administrator: autostart (as in Settings), and an older copy in the user's folder goes away
Filename: "{app}\WeyrdRGB.exe"; Parameters: "--installed autostart"; Flags: runasoriginaluser; Tasks: autostart
Filename: "{app}\WeyrdRGB.exe"; Parameters: "--installed"; Flags: runasoriginaluser; Tasks: not autostart
; the light service follows the app's version
Filename: "{app}\WeyrdRGB.exe"; Parameters: "--service lights-install"; Check: HasLightService
Filename: "{app}\WeyrdRGB.exe"; Description: "Start WeyrdRGB"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: files; Name: "{app}\WeyrdRGB.exe.old*"
Type: files; Name: "{app}\WeyrdRGB.exe.new"

[Code]
const
  WebViewKey = 'Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';

function HasWebView(Root: Integer; Key: String): Boolean;
var
  V: String;
begin
  Result := RegQueryStringValue(Root, Key, 'pv', V) and (V <> '') and (V <> '0.0.0.0');
end;

function NeedWebView: Boolean;
begin
  Result := not (HasWebView(HKLM32, 'SOFTWARE\' + WebViewKey) or HasWebView(HKCU, 'Software\' + WebViewKey));
end;

function HasLightService: Boolean;
begin
  Result := RegKeyExists(HKLM, 'SYSTEM\CurrentControlSet\Services\WeyrdRGBLights');
end;

var
  Offered: Boolean;

{ An older copy in the user's own folder goes away: what it had is ticked here. }
procedure CurPageChanged(CurPageID: Integer);
begin
  if (CurPageID <> wpSelectTasks) or Offered then
    exit;
  Offered := True;
  if FileExists(ExpandConstant('{userdesktop}\WeyrdRGB.lnk')) then
    WizardSelectTasks('desktop');
  if RegKeyExists(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\WeyrdRGB_is1') and
     not RegValueExists(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'WeyrdRGB') then
    WizardSelectTasks('!autostart');
end;

{ /DIR= could name a folder that other programs can write to. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if CompareText(ExpandConstant('{app}'), ExpandConstant('{commonpf64}\WeyrdRGB')) <> 0 then
    Result := 'WeyrdRGB is installed into Program Files only. For another folder, take the portable copy.';
end;

function NeedPawnIO: Boolean;
begin
  Result := not RegKeyExists(HKLM, 'SYSTEM\CurrentControlSet\Services\PawnIO');
end;

function NeedOpenRGB: Boolean;
begin
  Result := not (FileExists(ExpandConstant('{commonpf64}\OpenRGB\OpenRGB.exe')) or RegKeyExists(HKLM, 'SYSTEM\CurrentControlSet\Services\OpenRGB'));
end;

procedure GetExtra(Task, Name, Id, Site: String);
var
  Code: Integer;
  Args: String;
begin
  if not WizardIsTaskSelected(Task) then
    exit;
  WizardForm.StatusLabel.Caption := 'Downloading and installing ' + Name + '...';
  { as the user: setup itself is an administrator here, and what cmd and the search for winget go by is the
    user's to change. The installers ask for permission themselves. }
  Args := '/d /c winget install --id ' + Id + ' --exact --source winget --silent --accept-package-agreements --accept-source-agreements --disable-interactivity';
  if not ExecAsOriginalUser(ExpandConstant('{cmd}'), Args, ExpandConstant('{sys}'), SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
    SuppressibleMsgBox(Name + ' could not be installed. You can get it from ' + Site + ' later. WeyrdRGB itself is installed.', mbInformation, MB_OK, IDOK);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep <> ssPostInstall then
    exit;
  GetExtra('webview', 'WebView2 Runtime', 'Microsoft.EdgeWebView2Runtime', 'https://developer.microsoft.com/microsoft-edge/webview2');
  { the driver first: OpenRGB looks for memory when it starts }
  GetExtra('pawnio', 'PawnIO', 'namazso.PawnIO', 'https://pawnio.eu');
  GetExtra('openrgb', 'OpenRGB', 'OpenRGB.OpenRGB', 'https://openrgb.org');
end;

{ Takes the sound module, the light service and the autostart entry away.
  The program is the only thing that can do it, so it stays when this fails, unless the user says otherwise. }
procedure TakeModuleOff;
var
  Exe: String;
  Code: Integer;
begin
  Exe := ExpandConstant('{app}\WeyrdRGB.exe');
  while FileExists(Exe) do
  begin
    if Exec(Exe, '--uninstall', '', SW_SHOW, ewWaitUntilTerminated, Code) and (Code = 0) then
      exit;
    case SuppressibleMsgBox('The WeyrdRGB sound module or light service could not be removed. That needs administrator permission.' + #13#10#13#10 +
      'Retry: ask again. Ignore: uninstall anyway and leave it installed. Abort: keep WeyrdRGB.', mbError, MB_ABORTRETRYIGNORE, IDABORT) of
      IDABORT: Abort;
      IDIGNORE: exit;
    end;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    TakeModuleOff;
  if CurUninstallStep = usPostUninstall then
    if DirExists(ExpandConstant('{userappdata}\WeyrdRGB')) then
      if SuppressibleMsgBox('Delete your WeyrdRGB settings and light profiles too?', mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES then
        DelTree(ExpandConstant('{userappdata}\WeyrdRGB'), True, True, True);
end;
