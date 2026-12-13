# Baut die MSI des Windows-Clients (echo-314) aus einer fertigen
# echo-client.exe. Lokal wie in CI:
#   cargo build --release -p echo-client
#   pwsh installer/windows/build-msi.ps1
# Die Version kommt aus [workspace.package] in Cargo.toml.
param(
    [string]$Exe = "target/release/echo-client.exe",
    [string]$Out = "target/msi/echo.msi"
)
$ErrorActionPreference = "Stop"
$root = Resolve-Path "$PSScriptRoot/../.."
Set-Location $root

# Die WiX-Version steht in .config/dotnet-tools.json; die Erweiterung muss
# dazu passen.
$uiExtension = "WixToolset.UI.wixext/5.0.2"

$manifest = Get-Content Cargo.toml -Raw
if ($manifest -notmatch '(?m)^version\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)') {
    throw "Keine Version in Cargo.toml gefunden."
}
# Windows Installer kennt nur Ziffern; ein Suffix wie -beta faellt weg.
$version = $Matches[1]

if (-not (Test-Path $Exe)) {
    throw "$Exe fehlt; erst cargo build --release -p echo-client."
}

dotnet tool restore
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
dotnet wix extension add -g $uiExtension
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

New-Item -ItemType Directory -Force (Split-Path $Out) | Out-Null
dotnet wix build installer/windows/echo.wxs `
    -ext WixToolset.UI.wixext `
    -culture de-DE `
    -d "Version=$version" `
    -d "ClientExe=$((Resolve-Path $Exe).Path)" `
    -bindpath installer/windows `
    -bindpath assets/brand `
    -o $Out
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$hash = (Get-FileHash $Out -Algorithm SHA256).Hash.ToLower()
"$hash  $(Split-Path $Out -Leaf)" | Out-File -Encoding ascii "$Out.sha256"
Write-Host "MSI ${version}: $Out"
