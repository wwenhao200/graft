; Copyright 2026 Graft Contributors
; SPDX-License-Identifier: Apache-2.0
;
; Inno Setup 6 installer script for Graft (Windows x64).
; Supports both interactive installation and silent in-place auto-updates:
;   graft-vX.Y.Z-windows-x86_64-setup.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-

#ifndef MyAppVersion
  #define MyAppVersion "0.1.5"
#endif

#ifndef MyStageDir
  #define MyStageDir "..\dist\stage"
#endif

#ifndef MyOutputDir
  #define MyOutputDir "..\dist"
#endif

#ifndef MyOutputBaseFilename
  #define MyOutputBaseFilename "graft-windows-x86_64-setup"
#endif

[Setup]
AppId={{8E9B7C3A-4D2F-4A1E-9B6C-5F8A2D3E1C04}
AppName=Graft
AppVersion={#MyAppVersion}
AppVerName=Graft {#MyAppVersion}
AppPublisher=Graft Contributors
DefaultDirName={autopf}\Graft
DefaultGroupName=Graft
UsePreviousAppDir=yes
UsePreviousGroup=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#MyOutputDir}
OutputBaseFilename={#MyOutputBaseFilename}
SetupIconFile=..\assets\icons\app-icon.ico
UninstallDisplayIcon={app}\graft.exe
UninstallDisplayName=Graft
LicenseFile=..\LICENSE
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#MyStageDir}\graft.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#MyStageDir}\hc.exe"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#MyStageDir}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#MyStageDir}\NOTICE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#MyStageDir}\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Graft"; Filename: "{app}\graft.exe"
Name: "{autodesktop}\Graft"; Filename: "{app}\graft.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\graft.exe"; Description: "{cm:LaunchProgram,Graft}"; Flags: nowait postinstall skipifsilent
