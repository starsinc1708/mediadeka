[Setup]
AppId={{1F207084-BE89-45B0-A9F4-22ED1B9F2C34}
AppName=Mediadeka Beta
AppVersion={#ProductVersion}
VersionInfoVersion={#ProductVersion}
DefaultDirName={localappdata}\Programs\Mediadeka Beta
DefaultGroupName=Mediadeka Beta
PrivilegesRequired=lowest
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0.26100
DisableProgramGroupPage=yes
UsePreviousAppDir=no
CloseApplications=no
Uninstallable=not IsIsolated
UninstallDisplayIcon={app}\mediadeka.exe
Compression=lzma2
SolidCompression=yes
CompressionThreads=1

[Files]
Source: "{#PayloadDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{group}\Mediadeka Beta"; Filename: "{app}\mediadeka.exe"; WorkingDir: "{app}"; Check: not IsIsolated

[Code]
function IsIsolated: Boolean;
begin
  Result := ExpandConstant('{param:ISOLATED|0}') = '1';
end;

function InitializeSetup: Boolean;
begin
  Result := (not IsIsolated) or (ExpandConstant('{param:DIR|}') <> '');
end;
