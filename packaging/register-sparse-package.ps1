<#
.SYNOPSIS
  Mendaftarkan Sparse Package lokal untuk Lily-Land agar izin
  Windows UserNotificationListener aktif di Windows 11.

.NOTES
  Tidak memodifikasi file sistem Windows.
  Untuk meredam banner notifikasi ganda bawaan Windows secara aman:
  buka Settings > System > Notifications, lalu matikan "Show notification banners"
  hanya untuk aplikasi yang sudah ingin ditampilkan lewat Lily-Land.
#>

param(
    [string]$ExternalLocation = (Resolve-Path "$PSScriptRoot\..\target\release").Path
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path (Join-Path $ExternalLocation "lily-land.exe"))) {
    throw "lily-land.exe tidak ditemukan di $ExternalLocation. Jalankan 'cargo build --release' terlebih dahulu."
}

$certName = "CN=LilyLandLocal"
$cert = Get-ChildItem Cert:\CurrentUser\My | Where-Object { $_.Subject -eq $certName } | Select-Object -First 1
if (-not $cert) {
    $cert = New-SelfSignedCertificate -Type Custom -Subject $certName -KeyUsage DigitalSignature `
        -FriendlyName "Lily-Land Local Dev" -CertStoreLocation "Cert:\CurrentUser\My" `
        -TextExtension @("2.5.29.37={text}1.3.6.1.5.5.7.3.3", "2.5.29.19={text}")
}

$assetsDir = Join-Path $PSScriptRoot "assets"
if (-not (Test-Path $assetsDir)) {
    New-Item -ItemType Directory -Path $assetsDir | Out-Null
}
Add-Type -AssemblyName System.Drawing
foreach ($spec in @(
    @{ Name = "StoreLogo.png"; Size = 50 },
    @{ Name = "Square44x44Logo.png"; Size = 44 },
    @{ Name = "Square150x150Logo.png"; Size = 150 }
)) {
    $out = Join-Path $assetsDir $spec.Name
    if (-not (Test-Path $out)) {
        $bmp = New-Object System.Drawing.Bitmap $spec.Size, $spec.Size
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.Clear([System.Drawing.Color]::FromArgb(255, 10, 10, 12))
        $brush = New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(255, 52, 211, 153))
        $pad = [int]($spec.Size * 0.28)
        $g.FillEllipse($brush, $pad, $pad, $spec.Size - 2 * $pad, $spec.Size - 2 * $pad)
        $g.Dispose()
        $bmp.Save($out, [System.Drawing.Imaging.ImageFormat]::Png)
        $bmp.Dispose()
    }
}

Write-Host "Mendaftarkan Sparse Package dari $PSScriptRoot ke $ExternalLocation..."
Add-AppxPackage -Register (Join-Path $PSScriptRoot "AppxManifest.xml") -ExternalLocation $ExternalLocation
Write-Host "Selesai! Jalankan ulang lily-land.exe untuk mengaktifkan listener notifikasi."
Write-Host "Tips meredam popup ganda: Settings > System > Notifications > pilih app > matikan banner."
