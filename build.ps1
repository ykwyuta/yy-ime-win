param([string]$DesktopFramework)

$ErrorActionPreference = 'Stop'
& "$PSScriptRoot/tools/build-native.ps1" -Architecture x64
& "$PSScriptRoot/tools/build-native.ps1" -Architecture x86

$arguments = @('publish', "$PSScriptRoot/src/Desktop", '-c', 'Release',
    '--output', "$PSScriptRoot/out/desktop", '--nologo')
if ($DesktopFramework) { $arguments += "-p:YyDesktopFramework=$DesktopFramework" }
& dotnet @arguments
if ($LASTEXITCODE -ne 0) { throw 'デスクトップパネルのビルドに失敗しました。' }
