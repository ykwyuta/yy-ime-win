#Requires -RunAsAdministrator
param([Parameter(Mandatory)][ValidateSet('Install', 'Uninstall')][string]$Action, [switch]$Rust, [switch]$X64Only)

$ErrorActionPreference = 'Stop'
if (-not [Environment]::Is64BitProcess -or
    [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64') {
    throw 'Windows x64 の 64 ビット PowerShell で実行してください。'
}

$root = Split-Path -Parent $PSScriptRoot
$source = Join-Path $root $(if ($Rust) { 'out/rust/ime' } else { 'out/ime' })
$install = Join-Path $env:ProgramFiles $(if ($Rust) { 'YY IME Rust' } else { 'YY IME' })
$binary = if ($Rust) { 'yy_ime_rust.dll' } else { 'YyIme.dll' }
$build = if ($Rust) { 'rust/build.ps1' } else { 'build.ps1' }
$displayName = if ($Rust) { 'YY IME (Rust)' } else { 'YY IME' }
$targets = @(
    @{ Architecture = 'x86'; Regsvr32 = "$env:windir\SysWOW64\regsvr32.exe" }
    @{ Architecture = 'x64'; Regsvr32 = "$env:windir\System32\regsvr32.exe" }
)

function Invoke-Registration($target, [bool]$remove) {
    $dll = Join-Path $install "$($target.Architecture)/$binary"
    $arguments = if ($remove) { "/s /u `"$dll`"" } else { "/s `"$dll`"" }
    $process = Start-Process -FilePath $target.Regsvr32 -ArgumentList $arguments -PassThru -Wait -WindowStyle Hidden
    if ($process.ExitCode -ne 0) {
        if (-not (Test-Path -LiteralPath $dll -PathType Leaf)) {
            throw "DLL がなくなりました。Windows セキュリティの「保護の履歴」で隔離されていないか確認してください。$dll"
        }
        throw "regsvr32 $($target.Architecture) が終了コード $($process.ExitCode) を返しました。"
    }
}

if ($Action -eq 'Install') {
    if ($X64Only) { $targets = @($targets | Where-Object { $_.Architecture -eq 'x64' }) }
    foreach ($target in $targets) {
        foreach ($name in $binary, 'dictionary.bin') {
            $path = Join-Path $source "$($target.Architecture)/$name"
            if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw "先に $build を実行してください。$path" }
        }
    }
    $registered = [System.Collections.Generic.List[object]]::new()
    try {
        foreach ($target in $targets) {
            $architecture = $target.Architecture
            $path = Join-Path $install $architecture
            New-Item -ItemType Directory -Force $path | Out-Null
            Copy-Item -LiteralPath (Join-Path $source "$architecture/$binary") -Destination $path -Force
            Copy-Item -LiteralPath (Join-Path $source "$architecture/dictionary.bin") -Destination $path -Force
        }
        foreach ($target in $targets) {
            Invoke-Registration $target $false
            $registered.Add($target)
        }
    }
    catch {
        foreach ($target in $registered) { Invoke-Registration $target $true }
        throw
    }
    Write-Output "$displayName を登録しました。Windows の日本語キーボード一覧から追加してください。"
    if ($X64Only) { Write-Warning '32 ビットアプリ用の DLL は登録していません。32 ビットアプリではこの IME を使えません。' }
}
else {
    foreach ($target in $targets) {
        $path = Join-Path $install $target.Architecture
        if (Test-Path -LiteralPath (Join-Path $path $binary) -PathType Leaf) {
            Invoke-Registration $target $true
        }
    }
    foreach ($target in $targets) {
        $path = Join-Path $install $target.Architecture
        foreach ($name in $binary, 'dictionary.bin') {
            $file = Join-Path $path $name
            if (Test-Path -LiteralPath $file -PathType Leaf) {
                try { Remove-Item -LiteralPath $file -ErrorAction Stop }
                catch { Write-Warning "使用中のファイルを削除できませんでした。サインアウト後に再実行してください。 $file" }
            }
        }
    }
}
