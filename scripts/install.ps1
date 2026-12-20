# Install a published 64-bit Windows build for this account.
[CmdletBinding()]
param(
    [ValidateSet('Manual','Background')][string]$Mode,
    [switch]$NoLaunch
)
$ErrorActionPreference = 'Stop'
if (!$env:LOCALAPPDATA -or ![Environment]::Is64BitOperatingSystem) { throw 'Bonfire needs 64-bit Windows.' }
if (!$Mode) {
    Write-Host "Bonfire v0.5.0`n  1  Start manually and open setup now`n  2  Run backups in the tray at sign-in"
    $answer = Read-Host 'Startup [1/2, default 1]'
    if ($answer -eq '2') { $Mode = 'Background' }
    elseif (!$answer -or $answer -eq '1') { $Mode = 'Manual' }
    else { throw 'Choose 1 or 2.' }
}
$install = Join-Path $env:LOCALAPPDATA 'Programs\Bonfire'
$desktop = Join-Path $install 'bonfire-desktop.exe'
$base = 'https://github.com/CyrixJD115/Bonfire/releases/download/v0.5.0'
$zip = 'bonfire-windows-x86_64.zip'
$temp = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
New-Item -Type Directory -Path $temp | Out-Null
try {
    foreach ($file in @($zip, "$zip.sha256")) {
        $dest = Join-Path $temp $file
        if ($env:BONFIRE_PACKAGE_DIR) { Copy-Item -LiteralPath (Join-Path $env:BONFIRE_PACKAGE_DIR $file) -Destination $dest }
        else { Invoke-WebRequest -UseBasicParsing -Uri "$base/$file" -OutFile $dest }
    }
    $archive = Join-Path $temp $zip
    $expected = ((Get-Content -LiteralPath "$archive.sha256" -Raw) -split '\s+')[0]
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $archive).Hash -ne $expected) { throw 'Bonfire download checksum mismatch.' }
    if (Get-Process -Name 'bonfire-desktop','bonfire' -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$install\*" }) {
        throw 'Quit Bonfire from the tray and stop the Bonfire service before updating.'
    }
    Expand-Archive -LiteralPath $archive -DestinationPath $install -Force
    $shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Bonfire.lnk'
    $link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
    $link.TargetPath = $desktop
    $link.WorkingDirectory = $install
    $link.Save()
    $run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
    if ($Mode -eq 'Background') {
        New-ItemProperty -Path $run -Name Bonfire -PropertyType String -Value ('"{0}" --minimized' -f $desktop) -Force | Out-Null
    } elseif ((Get-ItemProperty -Path $run -Name Bonfire -ErrorAction SilentlyContinue).Bonfire -like "*$desktop*") {
        Remove-ItemProperty -Path $run -Name Bonfire
    }
    Write-Host "Installed Bonfire in $install ($Mode startup)."
    if (!$NoLaunch) { Start-Process -FilePath $desktop }
} finally {
    Remove-Item -LiteralPath $temp -Recurse -Force
}
