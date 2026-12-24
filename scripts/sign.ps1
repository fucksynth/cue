param([Parameter(Mandatory=$true)][string]$Exe)
$ErrorActionPreference = 'Stop'
$exePath=(Resolve-Path -LiteralPath $Exe).Path
$version=(Get-Content "$PSScriptRoot/../Cargo.toml" | Select-String '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$key=[Security.Cryptography.CngKey]::Open('cue-release-v1')
try {
    $pub=$key.Export([Security.Cryptography.CngKeyBlobFormat]::EccPublicBlob)
    $expected=[IO.File]::ReadAllBytes("$PSScriptRoot/../src/release.pub")
    if ([Convert]::ToBase64String([byte[]](@(4)+$pub[8..71])) -ne [Convert]::ToBase64String($expected)) {throw 'unexpected signing key'}
    $ecdsa=[Security.Cryptography.ECDsaCng]::new($key)
    $hash=[Security.Cryptography.SHA256]::Create().ComputeHash([IO.File]::ReadAllBytes($exePath))
    $msg=[Text.Encoding]::ASCII.GetBytes("cue/windows-x64/v$version`n")+$hash
    $signature=$ecdsa.SignData([byte[]]$msg,[Security.Cryptography.HashAlgorithmName]::SHA256)
    [IO.File]::WriteAllBytes("$exePath.sig",$signature)
} finally { if($ecdsa){$ecdsa.Dispose()}; $key.Dispose() }
