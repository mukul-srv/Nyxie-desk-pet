$ErrorActionPreference = 'Stop'

if (-not (Get-Command winget -ErrorAction SilentlyContinue)) {
    throw 'winget is required. Install or update App Installer from Microsoft Store, then rerun this script.'
}

Write-Host 'Installing Microsoft Visual Studio Build Tools with the C++ desktop workload and recommended Windows SDK components.'
winget install --id Microsoft.VisualStudio.2022.BuildTools --exact --source winget --accept-source-agreements --accept-package-agreements --override '--wait --passive --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended'
if ($LASTEXITCODE -ne 0) { throw "Visual Studio Build Tools installation failed with exit code $LASTEXITCODE." }

Write-Host 'Installing Rustup for the MSVC target.'
winget install --id Rustlang.Rustup --exact --source winget --accept-source-agreements --accept-package-agreements
if ($LASTEXITCODE -ne 0) { throw "Rustup installation failed with exit code $LASTEXITCODE." }

Write-Host 'Setup installed. Open a new PowerShell window, run rustup default stable-x86_64-pc-windows-msvc, then run cargo build --release from companion.'
