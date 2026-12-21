; Inno Setup 6 安装脚本，由 packaging/windows/package.ps1 调用。
; 预处理变量可通过 ISCC 的 /D 参数覆盖：
;   AppVersion  安装包版本
;   AppExe      cemcl.exe 的路径
;   RootDir     仓库根目录（用于定位 LICENSE）
;   OutputDir   输出目录

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef RootDir
  #define RootDir AddBackslash(SourcePath) + "..\.."
#endif
#ifndef AppExe
  #define AppExe RootDir + "\target\release\cemcl.exe"
#endif
#ifndef OutputDir
  #define OutputDir RootDir + "\dist"
#endif

#define AppName "CEMCL"
#define AppExeName "cemcl.exe"

[Setup]
; AppId 用于识别升级与卸载，发布后不要修改。
AppId={{D5025619-F429-4E03-B48D-F28090BE06D0}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=a2559fb
AppPublisherURL=https://github.com/a2559fb/CEMCL
AppSupportURL=https://github.com/a2559fb/CEMCL/issues
AppUpdatesURL=https://github.com/a2559fb/CEMCL/releases
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
; 默认按当前用户安装，用户可在向导中切换为所有用户安装。
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
LicenseFile={#RootDir}\LICENSE
OutputDir={#OutputDir}
OutputBaseFilename=CEMCL-{#AppVersion}-windows-x64-setup
SetupIconFile=cemcl.ico
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
; 简体中文语言文件不随所有 Inno Setup 版本提供，存在时才启用。
#if FileExists(AddBackslash(CompilerPath) + "Languages\ChineseSimplified.isl")
Name: "chinesesimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"
#endif

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#AppExe}"; DestDir: "{app}"; DestName: "{#AppExeName}"; Flags: ignoreversion
Source: "{#RootDir}\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExeName}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent
