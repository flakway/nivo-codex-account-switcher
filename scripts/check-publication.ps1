[CmdletBinding()]
param([string]$BinaryPath)
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path $PSScriptRoot -Parent)
try {
    $files = @(git -c core.quotepath=false ls-files)
    if ($LASTEXITCODE -ne 0 -or !$files.Count) { throw 'No tracked files to inspect.' }
    $blocked = '(^|/)(auth\.json|state\.json|\.env(?:\..*)?|profiles|device-reset-backups|browser-profiles|\.codex|target|renders)(/|$)|\.(exe|dll|zip|log|dmp|db|sqlite\d*|pem|key)$'
    $failed = @()
    foreach ($file in $files) {
        if ($file -match $blocked) { $failed += "Forbidden path: $file"; continue }
        if ([IO.Path]::GetExtension($file) -in @('.png', '.jpg', '.ico')) { continue }
        $body = [IO.File]::ReadAllText((Join-Path $PWD $file))
        # Report only the file and rule, never the matched credential.
        $rules = @{
            'GitHub credential' = '(?:gh[pousr]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{40,})'
            'API credential' = 'sk-(?:proj-|svcacct-)?[A-Za-z0-9_-]{32,}'
            'JWT credential' = 'eyJ[A-Za-z0-9_-]{16,}\.[A-Za-z0-9_-]{16,}\.[A-Za-z0-9_-]{16,}'
            'Private key' = '-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----'
            'Machine user path' = '(?i)[a-z]:[\\/]+Users[\\/]+(?!Public(?:[\\/]|$)|Default(?:[\\/]|$))[^\s"<>]+'
            'Private email' = '(?i)[a-z0-9._%+-]+@(?:gmail|outlook|hotmail|yandex|mail|icloud)\.[a-z]{2,}'
        }
        # Third-party attribution is preserved, including dependency author emails.
        if ($file -eq 'THIRD_PARTY.txt') { $rules.Remove('Private email') }
        foreach ($rule in $rules.Keys) {
            if ($body -match $rules[$rule]) { $failed += "${file}: $rule" }
        }
    }
    if ($BinaryPath) {
        $bytes = [IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $BinaryPath))
        foreach ($encoding in @([Text.Encoding]::Latin1, [Text.Encoding]::Unicode)) {
            $content = $encoding.GetString($bytes)
            if ($content -match '(?i)[a-z]:[\\/]+Users[\\/]') {
                $failed += 'Binary contains an absolute Windows user path. Rebuild with scripts/prepare-build.ps1.'
            }
            if ($content -match '(?:gh[pousr]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{40,}|sk-(?:proj-|svcacct-)?[A-Za-z0-9_-]{32,})') {
                $failed += 'Binary contains a credential-shaped string.'
            }
        }
    }
    if ($failed.Count) { throw ($failed -join "`n") }
    Write-Output "Publication guard passed: $($files.Count) tracked files."
} finally { Pop-Location }
