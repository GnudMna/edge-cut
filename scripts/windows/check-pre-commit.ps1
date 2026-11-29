# ========================================================================
# Script Name : check-pre-commit.ps1
# Description : pre-commit フック用の軽量品質チェック(cargo fmt --check)
# Usage       : Git フック経由、または手動で ./check-pre-commit.ps1
# Requires    : PowerShell 7.0+
# ========================================================================

#requires -Version 7.0

# シェルオプションを設定(エラー時に即終了)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if ($env:EDGE_CUT_SKIP_HOOK -eq '1') {
    Write-Host 'note: pre-commit をスキップ (EDGE_CUT_SKIP_HOOK=1)'
    exit 0
}

# プロジェクトルートへ移動
. (Join-Path $PSScriptRoot '..\common\cd-project-root.ps1')

# ネイティブコマンドの終了コード検査ヘルパーを読み込み
. (Join-Path $PSScriptRoot '..\common\invoke-native.ps1')

Write-Host 'pre-commit: コード整形を検証中...'
try {
    Invoke-Native cargo fmt --check
} catch {
    Write-Host ''
    Write-Host $_.Exception.Message
    Write-Host '  修正: cargo fmt --all または ./scripts/windows/format.ps1'
    Write-Host '  スキップ: git commit --no-verify'
    exit 1
}
