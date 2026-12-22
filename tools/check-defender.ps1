# ビルド成果物を Microsoft Defender で検査し、誤検知の報告に必要な情報を表示する。
# 検査のみを行い、除外設定や隔離操作はしない。
param([Parameter(Mandatory)][string[]]$Path)

$ErrorActionPreference = 'Stop'
$platform = Get-ChildItem "$env:ProgramData/Microsoft/Windows Defender/Platform/*/MpCmdRun.exe" -ErrorAction SilentlyContinue |
    Where-Object { $_.Directory.Name -match '^\d+(\.\d+){1,3}(-|$)' } |
    Sort-Object { [version]($_.Directory.Name -replace '-.*$') } | Select-Object -Last 1
$scanner = if ($platform) { $platform.FullName } else { "$env:ProgramFiles/Windows Defender/MpCmdRun.exe" }
if (-not (Test-Path -LiteralPath $scanner)) { throw 'Microsoft Defender が見つかりません。' }

$status = Get-MpComputerStatus -ErrorAction SilentlyContinue
if ($status) {
    Write-Output "定義 $($status.AntivirusSignatureVersion) / エンジン $($status.AMEngineVersion) / リアルタイム保護 $($status.RealTimeProtectionEnabled)"
}
$failed = $false
foreach ($item in $Path) {
    if (-not (Test-Path -LiteralPath $item -PathType Leaf)) {
        Write-Output "見つかりません(隔離された可能性があります): $item"
        $failed = $true
        continue
    }
    $file = (Resolve-Path -LiteralPath $item).ProviderPath
    Write-Output "$file"
    Write-Output "  SHA-256: $((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash)"
    Write-Output "  署名: $((Get-AuthenticodeSignature -LiteralPath $file).Status)"
    $result = & $scanner -Scan -ScanType 3 -File $file -DisableRemediation
    $code = $LASTEXITCODE
    $result | ForEach-Object { Write-Output "  $_" }
    if ($code -ne 0) { $failed = $true }
}
if ($failed) {
    Get-MpThreatDetection -ErrorAction SilentlyContinue |
        Sort-Object InitialDetectionTime -Descending | Select-Object -First 5 |
        ForEach-Object {
            $threat = Get-MpThreat -ThreatID $_.ThreatID -ErrorAction SilentlyContinue
            Write-Output "検出履歴: $($threat.ThreatName) $($_.InitialDetectionTime) $($_.Resources -join ', ')"
        }
    Write-Error '検出されたか、検査を完了できませんでした。' -ErrorAction Continue
    exit 1
}
Write-Output '検出はありませんでした。'
exit 0
