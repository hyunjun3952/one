; The installer: the same files as the portable zip, for the current user only (no administrator), made by
; `sh scripts/dev.sh package` with Inno Setup's ISCC:
;   ISCC /DVersion=x.y.z /DSource=dist\one-x.y.z /DOutput=dist installer\one.iss
; The user's settings, recovery data and fonts (%APPDATA%\one) are never touched: not on an upgrade, not on
; uninstall. Projects and recordings are wherever the user saved them.

#ifndef Version
  #error Pass /DVersion=x.y.z
#endif
#ifndef Source
  #error Pass /DSource=<the folder of the zip's files>
#endif
#ifndef Output
  #define Output "dist"
#endif

[Setup]
; One id for every version, so that a new one installs over the old one and the uninstaller stays one.
AppId={{4E7F5139-3B51-42F7-9DBA-3099EB562CF7}
AppName=one
AppVersion={#Version}
AppVerName=one {#Version}
AppPublisher=one
VersionInfoVersion={#Version}
; Per user: %LOCALAPPDATA%\Programs\one, nothing asked of an administrator.
PrivilegesRequired=lowest
DefaultDirName={autopf}\one
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; A running copy is closed before its files are replaced, and not started again by itself.
CloseApplications=yes
RestartApplications=no
SetupIconFile=..\assets\icon\one.ico
UninstallDisplayIcon={app}\one.exe
UninstallDisplayName=one
WizardStyle=modern
OutputDir={#Output}
OutputBaseFilename=one-{#Version}-setup
Compression=lzma2/max
SolidCompression=yes

[Languages]
Name: "ko"; MessagesFile: "compiler:Languages\Korean.isl"

[Tasks]
Name: "desktop"; Description: "바탕 화면에 바로 가기 만들기"; Flags: unchecked

[Files]
; Exactly what the zip holds. An upgrade writes over them; the uninstaller removes what it installed.
; The program comes last, so that an upgrade that breaks off before it leaves the old one with all its libraries.
Source: "{#Source}\*"; Excludes: "\one.exe"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs; AfterInstall: Keep
Source: "{#Source}\one.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\one"; Filename: "{app}\one.exe"
Name: "{autodesktop}\one"; Filename: "{app}\one.exe"; Tasks: desktop

[Run]
Filename: "{app}\one.exe"; Description: "one 실행"; Flags: nowait postinstall skipifsilent

[Code]
var
  Kept: String;

procedure Keep;
begin
  Kept := Kept + '|' + Lowercase(ExtractFileName(CurrentFileName)) + '|';
end;

procedure DeleteOld(Pattern: String);
var
  Found: TFindRec;
begin
  if FindFirst(ExpandConstant('{app}\') + Pattern, Found) then
  try
    repeat
      if Pos('|' + Lowercase(Found.Name) + '|', Kept) = 0 then
        DeleteFile(ExpandConstant('{app}\') + Found.Name);
    until not FindNext(Found);
  finally
    FindClose(Found);
  end;
end;

// FFmpeg's libraries carry their version in their names: an upgrade to a newer FFmpeg leaves no old ones. Only once
// the new ones are there, so that the program never lies without any.
procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and (Pos('|avcodec', Kept) > 0) then
  begin
    // By their whole names: the user may have picked a folder that holds other programs too.
    DeleteOld('avcodec-*.dll');
    DeleteOld('avdevice-*.dll');
    DeleteOld('avfilter-*.dll');
    DeleteOld('avformat-*.dll');
    DeleteOld('avutil-*.dll');
    DeleteOld('swresample-*.dll');
    DeleteOld('swscale-*.dll');
  end;
end;
