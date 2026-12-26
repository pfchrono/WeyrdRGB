<# The key that signs updates. The app takes a new version only with a signature by it (rust/src/update.rs).
  pwsh tools/sign.ps1 -NewKey              makes the key, once: the public half into assets/update.pub
  pwsh tools/sign.ps1 -Backup D:\key.pem   a copy of the key under a password it asks for; keep it off this PC
  pwsh tools/sign.ps1 -Restore D:\key.pem  that copy back, on this or another PC
  pwsh tools/sign.ps1 -Exe X.exe -Ver 1.2.3   writes X.exe.sig (tools/package.py does this)
The key lies in %USERPROFILE%\.weyrdrgb, encrypted by Windows for this user account. Without it and without a
backup no update can be signed for the copies already installed: people would have to install by hand. #>
param([switch]$NewKey, [string]$Backup, [string]$Restore, [string]$Exe, [string]$Ver)
$ErrorActionPreference = 'Stop'
$dir = Join-Path $HOME '.weyrdrgb'
$file = Join-Path $dir 'update-key.bin'
$pub = Join-Path $PSScriptRoot '..\assets\update.pub'
$scope = [Security.Cryptography.DataProtectionScope]::CurrentUser

# .NET has a current folder of its own
function Get-Full($p) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($p) }
function Get-Public($k) { $q = $k.ExportParameters($false).Q; [Convert]::ToHexString([byte[]]($q.X + $q.Y)).ToLower() }
function Save-Key($k) {
    if (Test-Path $file) { throw "There is a key already: $file" }
    New-Item -ItemType Directory -Force $dir | Out-Null
    [IO.File]::WriteAllBytes($file, [Security.Cryptography.ProtectedData]::Protect($k.ExportPkcs8PrivateKey(), $null, $scope))
}
function Open-Key {
    if (-not (Test-Path $file)) { throw "No signing key here ($file)" }
    $k = [Security.Cryptography.ECDsa]::Create()
    $k.ImportPkcs8PrivateKey([Security.Cryptography.ProtectedData]::Unprotect([IO.File]::ReadAllBytes($file), $null, $scope), [ref]0)
    $k
}
function Read-Password($what) { [Net.NetworkCredential]::new('', (Read-Host $what -AsSecureString)).Password }

if ($NewKey) {
    if ([IO.File]::ReadAllText($pub).Trim()) { throw 'assets/update.pub has a key already: installed copies trust only that one' }
    if (Test-Path -LiteralPath $file) {
        $k = Open-Key # made before, but its public half did not get written
    } else {
        $k = [Security.Cryptography.ECDsa]::Create([Security.Cryptography.ECCurve+NamedCurves]::nistP256)
        Save-Key $k
    }
    [IO.File]::WriteAllText($pub, (Get-Public $k) + "`n")
    "Key made: $file. Make a backup now: pwsh tools/sign.ps1 -Backup <file>"
} elseif ($Backup) {
    $Backup = Get-Full $Backup
    if (Test-Path -LiteralPath $Backup) { throw "$Backup exists" }
    $k = Open-Key
    $a = Read-Password 'Password for the backup (12 characters or more)'
    if ($a.Length -lt 12) { throw 'Too short' }
    if ($a -cne (Read-Password 'Again')) { throw 'The passwords differ' }
    $how = [Security.Cryptography.PbeParameters]::new([Security.Cryptography.PbeEncryptionAlgorithm]::Aes256Cbc, [Security.Cryptography.HashAlgorithmName]::SHA256, 600000)
    [IO.File]::WriteAllText($Backup, $k.ExportEncryptedPkcs8PrivateKeyPem($a, $how))
    "Backup written: $Backup"
} elseif ($Restore) {
    $Restore = Get-Full $Restore
    $k = [Security.Cryptography.ECDsa]::Create()
    $k.ImportFromEncryptedPem([IO.File]::ReadAllText($Restore), (Read-Password 'Password of the backup'))
    if ((Get-Public $k) -ne [IO.File]::ReadAllText($pub).Trim()) { throw 'This is not the key the app trusts (assets/update.pub)' }
    Save-Key $k
    "Key restored: $file"
} elseif ($Exe -and $Ver) {
    $Exe = Get-Full $Exe
    $k = Open-Key
    if ((Get-Public $k) -ne [IO.File]::ReadAllText($pub).Trim()) { throw 'The key here is not the one the app trusts (assets/update.pub)' }
    $sum = (Get-FileHash -Algorithm SHA256 -LiteralPath $Exe).Hash.ToLower()
    $text = [Text.Encoding]::ASCII.GetBytes("WeyrdRGB update`n$Ver`n$sum`n")
    [IO.File]::WriteAllText("$Exe.sig", [Convert]::ToHexString($k.SignData($text, [Security.Cryptography.HashAlgorithmName]::SHA256)).ToLower())
    "$Exe.sig"
} else { Get-Help $PSCommandPath }
