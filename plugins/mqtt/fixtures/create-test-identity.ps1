# Generate a one-use certificate and private key for the loopback fixture.
$ErrorActionPreference = 'Stop'
$key = [System.Security.Cryptography.RSA]::Create(2048)
try {
    $request = [System.Security.Cryptography.X509Certificates.CertificateRequest]::new(
        'CN=localhost', $key, [System.Security.Cryptography.HashAlgorithmName]::SHA256,
        [System.Security.Cryptography.RSASignaturePadding]::Pkcs1)
    $hostName = [System.Security.Cryptography.X509Certificates.SubjectAlternativeNameBuilder]::new()
    $hostName.AddIpAddress([System.Net.IPAddress]::Loopback)
    $request.CertificateExtensions.Add($hostName.Build())
    $purposes = [System.Security.Cryptography.OidCollection]::new()
    $null = $purposes.Add([System.Security.Cryptography.Oid]::new('1.3.6.1.5.5.7.3.1'))
    $request.CertificateExtensions.Add(
        [System.Security.Cryptography.X509Certificates.X509EnhancedKeyUsageExtension]::new($purposes, $false))
    $now = [DateTimeOffset]::UtcNow
    $identity = $request.CreateSelfSigned($now.AddMinutes(-5), $now.AddHours(1))
    try {
        $bundle = $identity.Export(
            [System.Security.Cryptography.X509Certificates.X509ContentType]::Pkcs12, 'fixture')
        [Console]::OpenStandardOutput().Write($bundle, 0, $bundle.Length)
        [Array]::Clear($bundle)
    } finally {
        $identity.Dispose()
    }
} finally {
    $key.Dispose()
}
