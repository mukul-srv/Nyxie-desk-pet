param(
    [switch]$Install,
    [switch]$TrustDevelopmentCertificate
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
$companion = Join-Path $repoRoot 'companion'
$packageSource = Join-Path $companion 'package'
$stage = Join-Path $companion 'target\notification-package'
$dist = Join-Path $companion 'dist'
$msix = Join-Path $dist 'Nyxie.NotificationListener.msix'
$exeDir = Join-Path $companion 'target\release'
$exe = Join-Path $exeDir 'nyxie.exe'
$publisher = 'CN=Mukul Nyxie Developer'
$packageName = 'Mukul.Nyxie.Companion'
$cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
if (Test-Path $cargoBin) { $env:Path = "$cargoBin;$env:Path" }

function Find-WindowsTool([string]$name) {
    $roots = @("${env:ProgramFiles(x86)}\Windows Kits\10\bin", "${env:ProgramFiles}\Windows Kits\10\bin")
    foreach ($root in $roots) {
        if (Test-Path $root) {
            $found = Get-ChildItem -Path $root -Filter $name -File -Recurse -ErrorAction SilentlyContinue |
                Where-Object { $_.FullName -match '\\x64\\' } |
                Sort-Object { try { [version]$_.Directory.Parent.Name } catch { [version]'0.0' } } -Descending |
                Select-Object -First 1
            if ($found) { return $found.FullName }
        }
    }
    throw "Could not find $name. Install the Windows 10/11 SDK through Visual Studio Installer."
}

Push-Location $companion
try {
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE." }
} finally { Pop-Location }
if (-not (Test-Path $exe)) { throw "Release executable not found: $exe" }

$mt = Find-WindowsTool 'mt.exe'
$makeappx = Find-WindowsTool 'MakeAppx.exe'
$signtool = Find-WindowsTool 'SignTool.exe'
$sideManifest = Join-Path $packageSource 'nyxie.exe.manifest'
& $mt "-manifest" $sideManifest "-outputresource:$exe;#1"
if ($LASTEXITCODE -ne 0) { throw "Could not add package identity to nyxie.exe (mt.exe exit $LASTEXITCODE)." }

New-Item -ItemType Directory -Path (Join-Path $stage 'Assets') -Force | Out-Null
Copy-Item -LiteralPath (Join-Path $packageSource 'Package.appxmanifest') -Destination (Join-Path $stage 'AppxManifest.xml')

# Generate the black-and-lime Nyxie tiles at the sizes declared in the manifest.
Add-Type -AssemblyName System.Drawing
function New-NyxieLogo([string]$path, [int]$size, [string]$spritePath) {
    $bitmap = New-Object System.Drawing.Bitmap $size, $size
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $graphics.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $graphics.Clear([System.Drawing.Color]::FromArgb(8, 11, 5))
    $graphics.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $graphics.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $sprite = [System.Drawing.Image]::FromFile($spritePath)
    $scale = [Math]::Min(($size * 0.86) / $sprite.Width, ($size * 0.86) / $sprite.Height)
    $width = [Math]::Max(1, [int][Math]::Round($sprite.Width * $scale))
    $height = [Math]::Max(1, [int][Math]::Round($sprite.Height * $scale))
    $left = [int](($size - $width) / 2)
    $top = [int](($size - $height) / 2)
    $graphics.DrawImage($sprite, $left, $top, $width, $height)
    $bitmap.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $sprite.Dispose(); $graphics.Dispose(); $bitmap.Dispose()
}
$nyxieSprite = Join-Path $repoRoot 'design\canonical_pose.png'
New-NyxieLogo (Join-Path $stage 'Assets\StoreLogo.png') 50 $nyxieSprite
New-NyxieLogo (Join-Path $stage 'Assets\Square44x44Logo.png') 44 $nyxieSprite
New-NyxieLogo (Join-Path $stage 'Assets\Square150x150Logo.png') 150 $nyxieSprite

New-Item -ItemType Directory -Path $dist -Force | Out-Null
if (Test-Path $msix) { Remove-Item -LiteralPath $msix -Force }
& $makeappx pack /d $stage /p $msix /nv
if ($LASTEXITCODE -ne 0) { throw "MakeAppx failed with exit code $LASTEXITCODE." }

$cert = Get-ChildItem Cert:\CurrentUser\My | Where-Object { $_.Subject -eq $publisher -and $_.NotAfter -gt (Get-Date) } | Sort-Object NotAfter -Descending | Select-Object -First 1
if (-not $cert) {
    $cert = New-SelfSignedCertificate -Type Custom -Subject $publisher -KeyAlgorithm RSA -KeyLength 2048 `
        -KeyUsage DigitalSignature -KeyExportPolicy NonExportable -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3') `
        -CertStoreLocation Cert:\CurrentUser\My -NotAfter (Get-Date).AddYears(3)
}
$userTrusted = Get-ChildItem Cert:\CurrentUser\TrustedPeople | Where-Object Thumbprint -eq $cert.Thumbprint
$userRoot = Get-ChildItem Cert:\CurrentUser\Root | Where-Object Thumbprint -eq $cert.Thumbprint
if ($Install -and -not $userTrusted -and -not $userRoot -and -not $TrustDevelopmentCertificate) {
    throw 'The package signer is not trusted for this user. Review the development certificate, then rerun with -Install -TrustDevelopmentCertificate to trust its public certificate in CurrentUser Root.'
}
if ($Install -and $TrustDevelopmentCertificate -and -not $userRoot) {
    $cerPath = Join-Path $env:TEMP 'Nyxie.PackageSigning.cer'
    try {
        Export-Certificate -Cert $cert -FilePath $cerPath -Force | Out-Null
        Import-Certificate -FilePath $cerPath -CertStoreLocation Cert:\CurrentUser\Root | Out-Null
    } finally {
        Remove-Item -LiteralPath $cerPath -Force -ErrorAction SilentlyContinue
    }
}
& $signtool sign /fd SHA256 /sha1 $cert.Thumbprint /s My $msix
if ($LASTEXITCODE -ne 0) { throw "SignTool failed with exit code $LASTEXITCODE." }

if ($Install) {
    Add-AppxPackage -Path $msix -ExternalLocation $exeDir -ForceUpdateFromAnyVersion
    Write-Host "Installed per-user package identity for $exeDir. Launch Nyxie normally and choose Enable notification relay."
} else {
        Write-Host "Built and signed $msix. Run with -Install to register the per-user sparse package; use -TrustDevelopmentCertificate only when the signer is not already trusted for this account."
}
