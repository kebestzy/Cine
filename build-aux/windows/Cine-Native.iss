; Independent preview installer: safe alongside the established GTK build.
; SPDX-License-Identifier: GPL-3.0-or-later
#define MyAppName "Cine Native"
#define MyAppExeName "Cine-Native.exe"
#ifndef MyAppVersion
  #define MyAppVersion "0.0.0"
#endif
[Setup]
AppId={{CA831E73-496D-4F83-96C9-988E572D2FCE}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher=Cine contributors
AppPublisherURL=https://github.com/kebestzy/Cine
DefaultDirName={localappdata}\Programs\Cine Native
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=installer
OutputBaseFilename=CineNativeSetup-{#MyAppVersion}
SetupIconFile=cine.ico
UninstallDisplayIcon={app}\cine.ico
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ChangesAssociations=yes
AllowNoIcons=yes
[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "associations"; Description: "Add Cine Native to Open With"; Flags: unchecked
[Files]
Source: "Cine-Native-Experiment\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "cine.ico"; DestDir: "{app}"; Flags: ignoreversion
[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\cine.ico"
Name: "{group}\{cm:UninstallProgram,{#MyAppName}}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\cine.ico"; Tasks: desktopicon
[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#MyAppName}}"; Flags: nowait postinstall skipifsilent
[Registry]
Root: HKCU; Subkey: "Software\Classes\CineNative.Video"; ValueType: string; ValueName: ""; ValueData: "Cine Native media"; Flags: uninsdeletekey; Tasks: associations
Root: HKCU; Subkey: "Software\Classes\CineNative.Video\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\cine.ico"; Tasks: associations
Root: HKCU; Subkey: "Software\Classes\CineNative.Video\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"" ""%1"""; Tasks: associations
; Each association has its own value; uninstall retains GTK's Cine.Video entries.
Root: HKCU; Subkey: "Software\Classes\.mp4\OpenWithProgids"; ValueType: string; ValueName: "CineNative.Video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: associations
Root: HKCU; Subkey: "Software\Classes\.mkv\OpenWithProgids"; ValueType: string; ValueName: "CineNative.Video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: associations
Root: HKCU; Subkey: "Software\Classes\.webm\OpenWithProgids"; ValueType: string; ValueName: "CineNative.Video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: associations
Root: HKCU; Subkey: "Software\Classes\.m3u8\OpenWithProgids"; ValueType: string; ValueName: "CineNative.Video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: associations
