param([switch]$Offline)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$manifest = Join-Path $PSScriptRoot 'Cargo.toml'
$options = @('build', '--locked', '--release', '--manifest-path', $manifest)
if ($Offline) { $options += '--offline' }

$target64 = 'x86_64-pc-windows-msvc'
$target32 = 'i686-pc-windows-msvc'
cargo @options --target $target64 --workspace
if ($LASTEXITCODE -ne 0) { throw 'Rust x64 ビルドに失敗しました。' }
cargo @options --target $target32 --package yy-ime-rust
if ($LASTEXITCODE -ne 0) { throw 'Rust x86 ビルドに失敗しました。' }

$out = Join-Path $root 'out/rust'
$panel = Join-Path $out 'panel'
$ime64 = Join-Path $out 'ime/x64'
$ime32 = Join-Path $out 'ime/x86'
New-Item -ItemType Directory -Force $panel, $ime64, $ime32 | Out-Null
Copy-Item -LiteralPath "$PSScriptRoot/target/$target64/release/yy-ime-panel.exe" -Destination $panel -Force
Copy-Item -LiteralPath "$PSScriptRoot/target/$target64/release/yy_ime_rust.dll" -Destination $ime64 -Force
Copy-Item -LiteralPath "$PSScriptRoot/target/$target32/release/yy_ime_rust.dll" -Destination $ime32 -Force
Copy-Item -LiteralPath "$root/LICENSE" -Destination $panel -Force
python "$root/tools/expand_dictionary.py" "$root/assets/dictionary.dat" "$ime64/dictionary.bin"
if ($LASTEXITCODE -ne 0) { throw '変換辞書の展開に失敗しました。' }
Copy-Item -LiteralPath "$ime64/dictionary.bin" -Destination $ime32 -Force
