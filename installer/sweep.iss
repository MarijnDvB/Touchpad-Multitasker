; Inno Setup script for Sweep. Build with installer\build.ps1.
; Per-user install (no admin), Start menu shortcut, optional autostart,
; uninstaller that also gives the three-finger swipe back to Windows.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif

[Setup]
AppId={{6F1B2C3D-8A4E-4F7B-9C2D-5E3A1B7C9D20}
AppName=Sweep
AppVersion={#AppVersion}
AppVerName=Sweep {#AppVersion}
AppPublisher=Sweep
DefaultDirName={localappdata}\Programs\Sweep
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.22000
OutputDir=..\dist
OutputBaseFilename=SweepSetup-{#AppVersion}
SetupIconFile=..\res\sweep.ico
UninstallDisplayIcon={app}\sweep.exe
UninstallDisplayName=Sweep
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; Sweep is closed by PrepareToInstall below; the Restart Manager would only ask.
CloseApplications=no

[Languages]
Name: "nl"; MessagesFile: "compiler:Languages\Dutch.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
nl.Autostart=Sweep starten wanneer Windows start
en.Autostart=Start Sweep when Windows starts
nl.LaunchNow=Sweep nu starten
en.LaunchNow=Start Sweep now
nl.SwipeNote=Sweep zet het eigen 3-vinger-veeggebaar van Windows uit. Bij de eerste start herstart Explorer daarom één keer (de taakbalk knippert kort).
en.SwipeNote=Sweep turns off Windows' own three-finger swipe. On first start Explorer restarts once for this (the taskbar flickers briefly).

[Tasks]
Name: "autostart"; Description: "{cm:Autostart}"

[Files]
Source: "..\target\release\sweep.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Sweep"; Filename: "{app}\sweep.exe"

[Run]
Filename: "{app}\sweep.exe"; Parameters: "--autostart on"; Tasks: autostart; Flags: runhidden waituntilterminated
Filename: "{app}\sweep.exe"; Parameters: "--autostart off"; Tasks: not autostart; Flags: runhidden waituntilterminated
Filename: "{app}\sweep.exe"; Description: "{cm:LaunchNow}"; Flags: postinstall nowait skipifsilent
Filename: "{app}\sweep.exe"; Flags: nowait; Check: WizardSilent

[UninstallRun]
; Closes Sweep, removes autostart and turns Windows' own swipe back on.
Filename: "{app}\sweep.exe"; Parameters: "--uninstall"; WorkingDir: "{sys}"; RunOnceId: "SweepCleanup"; Flags: runhidden waituntilterminated

[UninstallDelete]
Type: dirifempty; Name: "{app}"

[Code]
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  Result := '';
  { Close a running Sweep with the new exe's --quit, so the file can be replaced. }
  ExtractTemporaryFile('sweep.exe');
  Exec(ExpandConstant('{tmp}\sweep.exe'), '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;

procedure InitializeWizard();
begin
  WizardForm.WelcomeLabel2.Caption := WizardForm.WelcomeLabel2.Caption + #13#10#13#10 + CustomMessage('SwipeNote');
end;
