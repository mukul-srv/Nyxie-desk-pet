$ErrorActionPreference = 'Stop'
$subject = 'CN=Mukul Nyxie Developer'
$trustHelper = Join-Path $PSScriptRoot 'trust-package-certificate.ps1'
$certificates = @(
    Get-ChildItem Cert:\CurrentUser\My, Cert:\CurrentUser\TrustedPeople, Cert:\CurrentUser\Root |
        Where-Object Subject -eq $subject |
        Sort-Object Thumbprint -Unique
)
foreach ($cert in $certificates) {
    $machinePath = "Cert:\LocalMachine\TrustedPeople\$($cert.Thumbprint)"
    if (Test-Path -LiteralPath $machinePath) {
        $cerPath = Join-Path $env:TEMP "Nyxie.PackageSigning.$($cert.Thumbprint).cer"
        Export-Certificate -Cert $cert -FilePath $cerPath -Force | Out-Null
        try {
            $arguments = '-NoProfile -ExecutionPolicy Bypass -File "{0}" -Action Remove -CertificatePath "{1}" -ExpectedThumbprint "{2}"' -f $trustHelper, $cerPath, $cert.Thumbprint
            $elevated = Start-Process -FilePath 'powershell.exe' -Verb RunAs -ArgumentList $arguments -Wait -PassThru -WindowStyle Hidden
            if ($elevated.ExitCode -ne 0) {
                throw "Elevated certificate cleanup failed with exit code $($elevated.ExitCode)."
            }
        } finally {
            Remove-Item -LiteralPath $cerPath -Force -ErrorAction SilentlyContinue
        }
    }
}
foreach ($storeName in @('My', 'TrustedPeople', 'Root')) {
    $storePath = "Cert:\CurrentUser\$storeName"
    Get-ChildItem -LiteralPath $storePath | Where-Object Subject -eq $subject | ForEach-Object {
        if ($storeName -eq 'My') {
            Remove-Item -LiteralPath $_.PSPath -DeleteKey -Force
        } else {
            Remove-Item -LiteralPath $_.PSPath -Force
        }
    }
}
Write-Host 'Removed Nyxie development signing certificates from the Windows user and Local Computer Trusted People stores.'
