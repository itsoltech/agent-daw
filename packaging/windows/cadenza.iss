; Agent DAW installer for Windows (Inno Setup 6.3+), built by package.ps1.
;
; Installs for the current user by default (no administrator rights, in
; %LOCALAPPDATA%\Programs\Agent DAW) or for every user
; (Program Files). Start menu shortcut, optional desktop shortcut, optional `agent-daw` on
; the PATH, .cdz / .cdzpack opened by agent-daw-gui, an uninstaller in Settings > Apps. The
; fixed AppId makes a newer installer upgrade the existing install in place. Projects,
; settings and the style library live in the user folders and are never removed.

#ifndef Dist
  #error Run package.ps1 to prepare the installer payload
#endif

[Setup]
AppId={{B479276C-A93C-48F9-9610-BE19E659937F}
AppName=Agent DAW
AppVersion={#AppVersion}
AppVerName=Agent DAW {#AppVersion}
AppPublisher=Agent DAW contributors
AppPublisherURL=https://github.com/itsoltech/agent-daw
AppSupportURL=https://github.com/itsoltech/agent-daw#readme
AppUpdatesURL=https://github.com/itsoltech/agent-daw/releases
VersionInfoVersion={#NumericVersion}
VersionInfoProductName=Agent DAW
VersionInfoDescription=Agent DAW Setup
DefaultDirName={autopf}\Agent DAW
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog commandline
#if VER >= 0x07000000
SetupArchitecture=x64
#endif
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
LicenseFile={#Dist}\LICENSE
SetupIconFile=..\icons\cadenza.ico
UninstallDisplayIcon={app}\agent-daw-gui.exe
UninstallDisplayName=Agent DAW
WizardStyle=modern
ShowLanguageDialog=auto
ChangesAssociations=yes
ChangesEnvironment=yes
CloseApplications=yes
Compression=lzma2/max
SolidCompression=yes
OutputDir={#OutputDir}
OutputBaseFilename=agent-daw-{#AppVersion}-windows-x86_64-setup

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
#if FileExists(CompilerPath + "Languages\Spanish.isl")
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"
#endif
#if FileExists(CompilerPath + "Languages\BrazilianPortuguese.isl")
Name: "ptbr"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
#endif
#if FileExists(CompilerPath + "Languages\French.isl")
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"
#endif
#if FileExists(CompilerPath + "Languages\German.isl")
Name: "de"; MessagesFile: "compiler:Languages\German.isl"
#endif
#if FileExists(CompilerPath + "Languages\Italian.isl")
Name: "it"; MessagesFile: "compiler:Languages\Italian.isl"
#endif
#if FileExists(CompilerPath + "Languages\Russian.isl")
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"
#endif
#if FileExists(CompilerPath + "Languages\Japanese.isl")
Name: "ja"; MessagesFile: "compiler:Languages\Japanese.isl"
#endif
#if FileExists(CompilerPath + "Languages\Korean.isl")
Name: "ko"; MessagesFile: "compiler:Languages\Korean.isl"
#endif
; Older versions of Inno Setup may have a local Simplified Chinese translation.
#if FileExists(CompilerPath + "Languages\ChineseSimplified.isl")
  #define ChineseIsl "compiler:Languages\ChineseSimplified.isl"
#elif FileExists(SourcePath + "ChineseSimplified.isl")
  #define ChineseIsl "ChineseSimplified.isl"
#endif
#ifdef ChineseIsl
Name: "zh"; MessagesFile: "{#ChineseIsl}"
#endif

[CustomMessages]
en.Integration=Integration:
en.AddToPath=Add the agent-daw command to the PATH (use it from a terminal)
en.Associate=Open .cdz projects and .cdzpack archives with Agent DAW
#if FileExists(CompilerPath + "Languages\Spanish.isl")
es.Integration=Integración:
es.AddToPath=Añadir el comando agent-daw al PATH (para usarlo desde una terminal)
es.Associate=Abrir los proyectos .cdz y los archivos .cdzpack con Agent DAW
#endif
#if FileExists(CompilerPath + "Languages\BrazilianPortuguese.isl")
ptbr.Integration=Integração:
ptbr.AddToPath=Adicionar o comando agent-daw ao PATH (para usá-lo em um terminal)
ptbr.Associate=Abrir projetos .cdz e arquivos .cdzpack com o Agent DAW
#endif
#if FileExists(CompilerPath + "Languages\French.isl")
fr.Integration=Intégration :
fr.AddToPath=Ajouter la commande agent-daw au PATH (pour l'utiliser dans un terminal)
fr.Associate=Ouvrir les projets .cdz et les archives .cdzpack avec Agent DAW
#endif
#if FileExists(CompilerPath + "Languages\German.isl")
de.Integration=Integration:
de.AddToPath=Befehl agent-daw zum PATH hinzufügen (zur Nutzung im Terminal)
de.Associate=.cdz-Projekte und .cdzpack-Archive mit Agent DAW öffnen
#endif
#if FileExists(CompilerPath + "Languages\Italian.isl")
it.Integration=Integrazione:
it.AddToPath=Aggiungi il comando agent-daw al PATH (per usarlo da un terminale)
it.Associate=Apri i progetti .cdz e gli archivi .cdzpack con Agent DAW
#endif
#if FileExists(CompilerPath + "Languages\Russian.isl")
ru.Integration=Интеграция:
ru.AddToPath=Добавить команду agent-daw в PATH (для работы в терминале)
ru.Associate=Открывать проекты .cdz и архивы .cdzpack в Agent DAW
#endif
#if FileExists(CompilerPath + "Languages\Japanese.isl")
ja.Integration=統合:
ja.AddToPath=agent-daw コマンドを PATH に追加する (ターミナルから使用)
ja.Associate=.cdz プロジェクトと .cdzpack アーカイブを Agent DAW で開く
#endif
#if FileExists(CompilerPath + "Languages\Korean.isl")
ko.Integration=통합:
ko.AddToPath=agent-daw 명령을 PATH에 추가 (터미널에서 사용)
ko.Associate=.cdz 프로젝트와 .cdzpack 아카이브를 Agent DAW로 열기
#endif
#ifdef ChineseIsl
zh.Integration=集成:
zh.AddToPath=将 agent-daw 命令添加到 PATH（在终端中使用）
zh.Associate=使用 Agent DAW 打开 .cdz 项目和 .cdzpack 归档
#endif

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "associate"; Description: "{cm:Associate}"; GroupDescription: "{cm:Integration}"
Name: "addtopath"; Description: "{cm:AddToPath}"; GroupDescription: "{cm:Integration}"

[Files]
Source: "{#Dist}\agent-daw-gui.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Dist}\agent-daw.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Dist}\LICENSE"; DestDir: "{app}"
Source: "{#Dist}\LICENSE-basic-pitch"; DestDir: "{app}"
Source: "{#Dist}\README.md"; DestDir: "{app}"
Source: "{#Dist}\README-Cadenza.md"; DestDir: "{app}"
Source: "{#Dist}\licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion recursesubdirs
Source: "{#Dist}\samples\*"; DestDir: "{app}\samples"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{autoprograms}\Agent DAW"; Filename: "{app}\agent-daw-gui.exe"
Name: "{autodesktop}\Agent DAW"; Filename: "{app}\agent-daw-gui.exe"; Tasks: desktopicon

[Registry]
; HKA = HKLM for an all-users install, HKCU for a per-user one.
; The extensions are shared with Cadenza. Register our handlers without
; changing the user's defaults or removing another app's values on uninstall.
Root: HKA; Subkey: "Software\Classes\.cdz\OpenWithProgids"; ValueType: string; ValueName: "AgentDAW.Project"; ValueData: ""; Flags: uninsdeletevalue; Tasks: associate
Root: HKA; Subkey: "Software\Classes\AgentDAW.Project"; ValueType: string; ValueName: ""; ValueData: "Agent DAW project"; Flags: uninsdeletekey; Tasks: associate
Root: HKA; Subkey: "Software\Classes\AgentDAW.Project\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\agent-daw-gui.exe,0"; Tasks: associate
Root: HKA; Subkey: "Software\Classes\AgentDAW.Project\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\agent-daw-gui.exe"" ""%1"""; Tasks: associate
Root: HKA; Subkey: "Software\Classes\.cdzpack\OpenWithProgids"; ValueType: string; ValueName: "AgentDAW.Archive"; ValueData: ""; Flags: uninsdeletevalue; Tasks: associate
Root: HKA; Subkey: "Software\Classes\AgentDAW.Archive"; ValueType: string; ValueName: ""; ValueData: "Agent DAW project archive"; Flags: uninsdeletekey; Tasks: associate
Root: HKA; Subkey: "Software\Classes\AgentDAW.Archive\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\agent-daw-gui.exe,0"; Tasks: associate
Root: HKA; Subkey: "Software\Classes\AgentDAW.Archive\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\agent-daw-gui.exe"" ""%1"""; Tasks: associate
Root: HKA; Subkey: "Software\Classes\Applications\agent-daw-gui.exe\SupportedTypes"; ValueType: string; ValueName: ".cdz"; ValueData: ""; Flags: uninsdeletekey; Tasks: associate
Root: HKA; Subkey: "Software\Classes\Applications\agent-daw-gui.exe\SupportedTypes"; ValueType: string; ValueName: ".cdzpack"; ValueData: ""; Tasks: associate

[Run]
Filename: "{app}\agent-daw-gui.exe"; Description: "{cm:LaunchProgram,Agent DAW}"; Flags: nowait postinstall skipifsilent
; /SILENT /RELAUNCH=1 launches the editor after an unattended upgrade.
Filename: "{app}\agent-daw-gui.exe"; Flags: nowait runasoriginaluser; Check: RelaunchRequested

[Code]
function RelaunchRequested: Boolean;
begin
  Result := WizardSilent and (ExpandConstant('{param:relaunch|0}') = '1');
end;

const
  UserEnvKey = 'Environment';
  SystemEnvKey = 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment';

function EnvRoot: Integer;
begin
  if IsAdminInstallMode then
    Result := HKEY_LOCAL_MACHINE
  else
    Result := HKEY_CURRENT_USER;
end;

function EnvKey: String;
begin
  if IsAdminInstallMode then
    Result := SystemEnvKey
  else
    Result := UserEnvKey;
end;

{ Path without any entry naming Dir (case-insensitive, trailing backslash ignored). }
function PathWithout(Path, Dir: String): String;
var
  Rest, Part: String;
  P: Integer;
begin
  Result := '';
  Rest := Path;
  while Rest <> '' do
  begin
    P := Pos(';', Rest);
    if P = 0 then
    begin
      Part := Rest;
      Rest := '';
    end
    else
    begin
      Part := Copy(Rest, 1, P - 1);
      Rest := Copy(Rest, P + 1, Length(Rest));
    end;
    if (Part <> '') and
       (CompareText(RemoveBackslashUnlessRoot(Part), RemoveBackslashUnlessRoot(Dir)) <> 0) then
    begin
      if Result <> '' then
        Result := Result + ';';
      Result := Result + Part;
    end;
  end;
end;

{ Adds the install folder to the PATH (once) or removes it. }
procedure SetPathEntry(Add: Boolean);
var
  Path, Dir, Updated: String;
begin
  Dir := ExpandConstant('{app}');
  if not RegQueryStringValue(EnvRoot, EnvKey, 'Path', Path) then
    Path := '';
  Updated := PathWithout(Path, Dir);
  if Add then
  begin
    if Updated <> '' then
      Updated := Updated + ';';
    Updated := Updated + Dir;
  end;
  if Updated <> Path then
    RegWriteExpandStringValue(EnvRoot, EnvKey, 'Path', Updated);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    SetPathEntry(WizardIsTaskSelected('addtopath'));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    SetPathEntry(False);
end;
