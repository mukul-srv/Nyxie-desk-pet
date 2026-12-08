$ErrorActionPreference = 'Stop'
$package = Get-AppxPackage -Name 'Mukul.Nyxie.Companion'
if ($package) {
    Remove-AppxPackage -Package $package.PackageFullName
    Write-Host 'Removed Nyxie notification listener package identity for this Windows user.'
} else {
    Write-Host 'Nyxie notification listener package is not installed for this Windows user.'
}
Write-Host 'The development signing certificate is still trusted. To remove it too, run toolsemove-notification-signing-certificate.ps1'
