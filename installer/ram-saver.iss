; Instalador de RAM Saver. Se instala solo para el usuario actual: no pide administrador.
; Compilar con build-release.ps1, que pasa la versión.
#ifndef Version
  #define Version "0.0.0"
#endif

[Setup]
AppId={{6B0B4B0E-52B1-4C57-9A43-9E0C6C0E7A51}
AppName=RAM Saver
AppVersion={#Version}
AppPublisher=Rikion
AppPublisherURL=https://github.com/Trukitro/ram-saver
AppSupportURL=https://github.com/Trukitro/ram-saver/issues
DefaultDirName={localappdata}\Programs\RAM Saver
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=..\dist
OutputBaseFilename=RAM-Saver-Setup
SetupIconFile=..\dist\logo.ico
UninstallDisplayIcon={app}\ram-saver.exe
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=no

[Languages]
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
es.Autostart=Abrir con Windows, en la bandeja (para que los avisos funcionen siempre)
en.Autostart=Start with Windows in the tray (so alerts always work)

[Tasks]
Name: "autostart"; Description: "{cm:Autostart}"; Flags: unchecked
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "..\dist\ram-saver.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\ram-saver.exe"; Flags: dontcopy

[Icons]
Name: "{autoprograms}\RAM Saver"; Filename: "{app}\ram-saver.exe"
Name: "{autodesktop}\RAM Saver"; Filename: "{app}\ram-saver.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "RAM Saver"; ValueData: """{app}\ram-saver.exe"" --tray"; Tasks: autostart
Root: HKCU; Subkey: "Software\RAM Saver"; Flags: dontcreatekey uninsdeletekey

[Run]
Filename: "{app}\ram-saver.exe"; Description: "{cm:LaunchProgram,RAM Saver}"; Flags: nowait postinstall skipifsilent
; Al actualizar desde la propia app se vuelve a abrir sola.
Filename: "{app}\ram-saver.exe"; Flags: nowait; Check: WizardSilent

[UninstallRun]
Filename: "{app}\ram-saver.exe"; Parameters: "--quit"; RunOnceId: "CerrarRamSaver"

[UninstallDelete]
Type: filesandordirs; Name: "{localappdata}\RAM Saver"

[Code]
// Cierra la copia abierta, esté donde esté, para poder reemplazarla.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  ExtractTemporaryFile('ram-saver.exe');
  Exec(ExpandConstant('{tmp}\ram-saver.exe'), '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Result := '';
end;

// El autoarranque también se puede activar desde la app: se quita siempre al desinstalar.
procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  if Step = usUninstall then
    RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'RAM Saver');
end;
