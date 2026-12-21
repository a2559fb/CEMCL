# 生成 Windows 安装包（Inno Setup 6）。
#
# 依赖：Rust 工具链、Inno Setup 6（winget install JRSoftware.InnoSetup）。
# 环境变量：
#   VERSION          覆盖版本，默认读取工作区 Cargo.toml
#   SKIP_BUILD=1     跳过 cargo build
#   CARGO_TARGET_DIR 与 cargo 相同
#   DIST_DIR         输出目录，默认 <仓库>\dist
#   ISCC             ISCC.exe 路径，默认自动查找
$ErrorActionPreference = 'Stop'

$Root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
Set-Location $Root

$Version = $env:VERSION
if (-not $Version) {
    $match = Select-String -Path (Join-Path $Root 'Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"' |
        Select-Object -First 1
    if (-not $match) { throw 'Cannot determine version from Cargo.toml' }
    $Version = $match.Matches[0].Groups[1].Value
}

$TargetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $Root 'target' }
$DistDir = if ($env:DIST_DIR) { $env:DIST_DIR } else { Join-Path $Root 'dist' }
New-Item -ItemType Directory -Force -Path $DistDir | Out-Null

if ($env:SKIP_BUILD -ne '1') {
    cargo build --release -p app --bin cemcl
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE" }
}

$AppExe = Join-Path $TargetDir 'release\cemcl.exe'
if (-not (Test-Path $AppExe)) { throw "Binary not found: $AppExe" }

$Iscc = $env:ISCC
if (-not $Iscc) {
    $Iscc = Get-Command 'iscc.exe' -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source
    if (-not $Iscc) {
        # 按安装位置查找，winget 按用户安装时位于 LOCALAPPDATA。
        $patterns = @(${env:ProgramFiles(x86)}, $env:ProgramFiles, (Join-Path $env:LOCALAPPDATA 'Programs')) |
            Where-Object { $_ } |
            ForEach-Object { Join-Path $_ 'Inno Setup*\ISCC.exe' }
        $Iscc = Get-ChildItem $patterns -ErrorAction SilentlyContinue |
            Sort-Object FullName -Descending |
            Select-Object -First 1 -ExpandProperty FullName
    }
}
if (-not $Iscc) { throw 'Inno Setup 6 (ISCC.exe) not found. Install it or set ISCC.' }

& $Iscc `
    "/DAppVersion=$Version" `
    "/DAppExe=$AppExe" `
    "/DRootDir=$Root" `
    "/DOutputDir=$DistDir" `
    (Join-Path $PSScriptRoot 'cemcl.iss')
if ($LASTEXITCODE -ne 0) { throw "ISCC failed with exit code $LASTEXITCODE" }

Write-Host "Installer written to $DistDir"
