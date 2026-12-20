# Run from an elevated PowerShell. Use the same account that owns the saves.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$DataRoot,
    [Parameter(Mandatory)][pscredential]$Credential
)
$ErrorActionPreference = 'Stop'
$binary = (Resolve-Path -LiteralPath $Executable).ProviderPath
$root = (Resolve-Path -LiteralPath $DataRoot).ProviderPath
if (!(Test-Path -LiteralPath $binary -PathType Leaf)) { throw 'Choose bonfire.exe' }
if (!(Test-Path -LiteralPath $root -PathType Container)) { throw 'Choose a Bonfire home directory' }
if ($root.EndsWith('\')) { throw 'Choose a folder below the drive root' }
$command = '"{0}" --service --home "{1}" serve' -f $binary, $root
New-Service -Name Bonfire -DisplayName 'Bonfire save backups' -BinaryPathName $command -Credential $Credential -StartupType Automatic
Start-Service -Name Bonfire
