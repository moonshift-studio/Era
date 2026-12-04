param(
    [switch]$SkipRust
)

$ErrorActionPreference = "Stop"
$Root = $PSScriptRoot

function Write-Step($message) {
    Write-Host ""
    Write-Host "== $message" -ForegroundColor Cyan
}

function Write-Fail($message) {
    Write-Host "   ERROR: $message" -ForegroundColor Red
    exit 1
}

function Test-Command($name) {
    return [bool](Get-Command $name -ErrorAction SilentlyContinue)
}

Write-Host "Era dependency setup"
Write-Host "--------------------"

Write-Step "Checking the toolchain"
foreach ($tool in @("node", "npm", "cargo")) {
    if (-not (Test-Command $tool)) {
        Write-Fail "$tool is not installed or not on PATH."
    }
}
Write-Host "   node $(& node --version) / npm $(& npm --version)"
Write-Host "   $(& cargo --version)"

Write-Step "Checking sibling dependencies"
foreach ($sibling in @("liquid-glass", "glass-ui", "Video Rendering Pipeline")) {
    $path = Join-Path (Split-Path $Root -Parent) $sibling
    if (-not (Test-Path -LiteralPath $path)) {
        Write-Fail "The sibling dependency '$sibling' is missing at $path."
    }
    Write-Host "   $path"
}

Write-Step "Installing frontend dependencies"
Push-Location $Root
try {
    & npm install
    if ($LASTEXITCODE -ne 0) {
        Write-Fail "npm install failed."
    }
}
finally {
    Pop-Location
}

if (-not $SkipRust) {
    Write-Step "Checking the Era backend and building the glass broker"
    Push-Location $Root
    try {
        & cargo check --manifest-path (Join-Path $Root "src-tauri\Cargo.toml") --lib
        if ($LASTEXITCODE -ne 0) {
            Write-Fail "cargo check failed. Check the FFmpeg and libclang prerequisites in the Video Rendering Pipeline README."
        }
        & cargo build --manifest-path (Join-Path $Root "src-tauri\Cargo.toml") --bin glass-broker
        if ($LASTEXITCODE -ne 0) {
            Write-Fail "cargo build failed. Check the FFmpeg and libclang prerequisites in the Video Rendering Pipeline README."
        }
    }
    finally {
        Pop-Location
    }
}

Write-Host ""
Write-Host "Setup complete. Start Era with: npm run tauri dev" -ForegroundColor Green
