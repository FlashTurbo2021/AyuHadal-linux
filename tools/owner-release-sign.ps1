# Owner PC only, normal logged-in user, no plaintext export.
[CmdletBinding()]
param(
 [Parameter(Mandatory=$true)][ValidateSet('Initialize','Public','Sign')][string]$Mode,
 [string]$KeyName='Hadal.Release.Signing.RSA3072.v1',
 [string]$Manifest,[string]$Signature,[string]$ExpectedManifestSha256,[string]$ExpectedPublicModulus
)
$ErrorActionPreference='Stop'
if($KeyName -notmatch '^Hadal\.Release\.Signing\.RSA3072\.v[1-9][0-9]{0,3}$'){throw 'Invalid signing key name'}
$provider=[System.Security.Cryptography.CngProvider]::MicrosoftSoftwareKeyStorageProvider
$opts=[System.Security.Cryptography.CngKeyOpenOptions]::None
if(-not [System.Security.Cryptography.CngKey]::Exists($KeyName,$provider,$opts)){
 if($Mode -ne 'Initialize'){throw 'Owner key missing; never generate replacement implicitly.'}
 $params=[System.Security.Cryptography.CngKeyCreationParameters]::new()
 $params.Provider=$provider;$params.ExportPolicy=[System.Security.Cryptography.CngExportPolicies]::None;$params.KeyUsage=[System.Security.Cryptography.CngKeyUsages]::Signing
 $params.KeyCreationOptions=[System.Security.Cryptography.CngKeyCreationOptions]::None
 $params.Parameters.Add([System.Security.Cryptography.CngProperty]::new('Length',[BitConverter]::GetBytes([int]3072),[System.Security.Cryptography.CngPropertyOptions]::None))
 $key=[System.Security.Cryptography.CngKey]::Create([System.Security.Cryptography.CngAlgorithm]::Rsa,$KeyName,$params)
}else{$key=[System.Security.Cryptography.CngKey]::Open($KeyName,$provider,$opts)}
try{
 if($key.IsMachineKey -or $key.IsEphemeral -or ($key.ExportPolicy -ne [System.Security.Cryptography.CngExportPolicies]::None -and $key.ExportPolicy -ne [System.Security.Cryptography.CngExportPolicies]::AllowExport) -or $key.KeyUsage -ne [System.Security.Cryptography.CngKeyUsages]::Signing){throw 'Expected persistent user-scoped signing key, no plaintext export.'}
 $rsa=[System.Security.Cryptography.RSACng]::new($key)
 try{
  if($rsa.KeySize -ne 3072){throw 'Expected RSA-3072'}
  $public=$rsa.ExportParameters($false);$modulus=[BitConverter]::ToString($public.Modulus).Replace('-','').ToLowerInvariant()
  if($modulus.Length -ne 768 -or [BitConverter]::ToString($public.Exponent).Replace('-','') -ne '010001'){throw 'Invalid public key'}
  if($Mode -ne 'Sign'){Write-Output $modulus;return}
  if(-not $ExpectedPublicModulus -or $ExpectedPublicModulus.ToLowerInvariant() -ne $modulus){throw 'Pinned public modulus mismatch'}
  if($ExpectedManifestSha256 -notmatch '^[a-fA-F0-9]{64}$' -or -not $Manifest -or -not $Signature){throw 'Required exact manifest SHA and new signature path'}
  $manifestPath=[IO.Path]::GetFullPath($Manifest);$signaturePath=[IO.Path]::GetFullPath($Signature)
  if($manifestPath -eq $signaturePath -or [IO.File]::Exists($signaturePath)){throw 'Signature path must be new'}
  $file=[IO.File]::Open($manifestPath,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
  try{if($file.Length -lt 1 -or $file.Length -gt 8192){throw 'Invalid manifest length'};$bytes=New-Object byte[] ([int]$file.Length);$offset=0;while($offset -lt $bytes.Length){$n=$file.Read($bytes,$offset,$bytes.Length-$offset);if($n -eq 0){throw 'Manifest truncated'};$offset+=$n}}finally{$file.Dispose()}
  $sha=[System.Security.Cryptography.SHA256]::Create();try{$digest=[BitConverter]::ToString($sha.ComputeHash($bytes)).Replace('-','').ToLowerInvariant()}finally{$sha.Dispose()}
  if($digest -ne $ExpectedManifestSha256.ToLowerInvariant()){throw 'Manifest SHA differs'}
  if(($bytes|Where-Object{$_ -gt 127 -or ($_ -lt 32 -and $_ -ne 10)}|Measure-Object).Count -ne 0){throw 'Expected ASCII LF'}
  $text=[Text.Encoding]::ASCII.GetString($bytes);$prefix=@('Hadal release manifest v1','repository=kpaakeh/Hadal','target=windows-x86_64','version=v') -join [char]10
  if(-not $text.StartsWith($prefix) -or -not $text.EndsWith([string][char]10)){throw 'Invalid Hadal manifest'}
  Write-Host $text;Write-Host "Manifest SHA-256: $digest";if((Read-Host 'Sign exactly this release? Type SIGN') -cne 'SIGN'){throw 'Owner declined'}
  $sig=$rsa.SignData($bytes,[System.Security.Cryptography.HashAlgorithmName]::SHA256,[System.Security.Cryptography.RSASignaturePadding]::Pss)
  if($sig.Length -ne 384 -or -not $rsa.VerifyData($bytes,$sig,[System.Security.Cryptography.HashAlgorithmName]::SHA256,[System.Security.Cryptography.RSASignaturePadding]::Pss)){throw 'Local signature verification failed'}
  $out=[IO.File]::Open($signaturePath,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
  try{$out.Write($sig,0,$sig.Length);$out.Flush($true)}finally{$out.Dispose()};Write-Output $signaturePath
 }finally{$rsa.Dispose()}
}finally{$key.Dispose()}
