$ErrorActionPreference = 'Stop'
# Put back any Windows pop-up settings Nyxie changed.
$banners = Join-Path $env:APPDATA 'nyxie/banners.json'
if (Test-Path -LiteralPath $banners) {
    $changed = Get-Content -LiteralPath $banners -Raw | ConvertFrom-Json
    foreach ($app in $changed.PSObject.Properties) {
        $key = "HKCU:/Software/Microsoft/Windows/CurrentVersion/Notifications/Settings/$($app.Name)".Replace('/', [string][char]92)
        if (-not (Test-Path -LiteralPath $key)) { continue }
        if ($null -eq $app.Value) {
            Remove-ItemProperty -LiteralPath $key -Name ShowBanner -ErrorAction SilentlyContinue
        } else {
            Set-ItemProperty -LiteralPath $key -Name ShowBanner -Value $app.Value
        }
    }
    Remove-Item -LiteralPath $banners -Force
}
$package = Get-AppxPackage -Name 'Mukul.Nyxie.Companion'
if ($package) {
    Remove-AppxPackage -Package $package.PackageFullName
    Write-Host 'Removed Nyxie notification listener package identity for this Windows user.'
} else {
    Write-Host 'Nyxie notification listener package is not installed for this Windows user.'
}
Write-Host 'The development signing certificate is still trusted. To remove it too, run toolsemove-notification-signing-certificate.ps1'
