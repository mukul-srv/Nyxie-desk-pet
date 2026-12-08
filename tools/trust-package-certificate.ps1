param(
    [Parameter(Mandatory = $true)]
    [ValidateSet('Import', 'Remove')]
    [string]$Action,
    [Parameter(Mandatory = $true)]
    [string]$CertificatePath,
    [Parameter(Mandatory = $true)]
    [string]$ExpectedThumbprint
)

$ErrorActionPreference = 'Stop'
$principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'This helper must run elevated to change Local Computer Trusted People.'
}

$certificate = [Security.Cryptography.X509Certificates.X509Certificate2]::new($CertificatePath)
if ($certificate.Thumbprint -ne $ExpectedThumbprint) {
    throw "Certificate thumbprint mismatch. Expected $ExpectedThumbprint, received $($certificate.Thumbprint)."
}

$storePath = "Cert:\LocalMachine\TrustedPeople\$ExpectedThumbprint"
if ($Action -eq 'Import') {
    if (-not (Test-Path -LiteralPath $storePath)) {
        Import-Certificate -FilePath $CertificatePath -CertStoreLocation Cert:\LocalMachine\TrustedPeople | Out-Null
    }
    Write-Host "Trusted Nyxie's package signer in Local Computer Trusted People: $ExpectedThumbprint"
} else {
    if (Test-Path -LiteralPath $storePath) {
        Remove-Item -LiteralPath $storePath -Force
    }
    Write-Host "Removed Nyxie's package signer from Local Computer Trusted People: $ExpectedThumbprint"
}
