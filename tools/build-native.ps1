param([ValidateSet('x64', 'x86')][string]$Architecture = 'x64', [switch]$Check)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
$vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $vs) { throw 'Visual Studio 2022 の C++ Build Tools が必要です。' }
$vcvars = Join-Path $vs 'VC/Auxiliary/Build/vcvarsall.bat'
$out = Join-Path $root "out/ime/$Architecture"
New-Item -ItemType Directory -Force $out | Out-Null
$build = Join-Path $out 'compile.cmd'
@"
@echo off
call "$vcvars" $Architecture || exit /b 1
cd /d "$out" || exit /b 1
cl /nologo /LD /MT /EHsc /std:c++20 /O2 /W4 /utf-8 /DUNICODE /D_UNICODE /DNOMINMAX "$root\src\Ime\Kana.cpp" "$root\src\Ime\Service.cpp" /link /DEF:"$root\src\Ime\Exports.def" /OUT:YyIme.dll ole32.lib oleaut32.lib uuid.lib user32.lib gdi32.lib advapi32.lib
"@ | Set-Content -Encoding Ascii $build
& $env:ComSpec /d /c $build
if ($LASTEXITCODE -ne 0) { throw 'IME DLL のビルドに失敗しました。' }
python "$PSScriptRoot/expand_dictionary.py" "$root/assets/dictionary.dat" "$out/dictionary.bin"
if ($LASTEXITCODE -ne 0) { throw '変換辞書の展開に失敗しました。' }
if ($Check) {
    $checkBuild = Join-Path $out 'check.cmd'
    @"
@echo off
call "$vcvars" $Architecture || exit /b 1
cd /d "$out" || exit /b 1
cl /nologo /MT /EHsc /std:c++20 /O2 /utf-8 /DNOMINMAX "$root\src\Ime\Kana.cpp" "$root\tools\checks\KanaCheck.cpp" /link /OUT:KanaCheck.exe advapi32.lib || exit /b 1
KanaCheck.exe
"@ | Set-Content -Encoding Ascii $checkBuild
    & $env:ComSpec /d /c $checkBuild
    if ($LASTEXITCODE -ne 0) { throw 'IME DLL の動作確認に失敗しました。' }
}
