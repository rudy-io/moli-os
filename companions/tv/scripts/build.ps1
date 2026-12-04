param([string]$Gradle = 'gradle')
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Push-Location (Join-Path $root 'web')
try {
    & npm ci --no-audit --no-fund
    if ($LASTEXITCODE -ne 0) { throw 'npm install failed' }
    & npm run build
    if ($LASTEXITCODE -ne 0) { throw 'web build failed' }
} finally { Pop-Location }
Push-Location $root
try {
    & $Gradle --no-daemon :app:assembleDebug :app:lintDebug
    if ($LASTEXITCODE -ne 0) { throw 'Android checks failed' }
} finally { Pop-Location }
