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
    [string]$ExternalLocation = ""
)

$ErrorActionPreference = "Stop"

try {
    if ([string]::IsNullOrWhiteSpace($ExternalLocation)) {
        $parentDir = Split-Path -Parent $PSScriptRoot
        $devReleaseDir = Join-Path $parentDir "target\release"
        if (Test-Path (Join-Path $parentDir "lily-land.exe")) {
            $ExternalLocation = (Resolve-Path $parentDir).Path
        } elseif (Test-Path (Join-Path $devReleaseDir "lily-land.exe")) {
            $ExternalLocation = (Resolve-Path $devReleaseDir).Path
        } else {
            $ExternalLocation = $parentDir
        }
    }

    $exePath = Join-Path $ExternalLocation "lily-land.exe"
    if (-not (Test-Path $exePath)) {
        throw "lily-land.exe tidak ditemukan di $ExternalLocation. Jalankan 'cargo build --release' terlebih dahulu."
    }

    # Cek Developer Mode (dibutuhkan untuk Add-AppxPackage -Register dengan ExternalLocation).
    $devKey = Get-ItemProperty "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock" -ErrorAction SilentlyContinue
    $devEnabled = ($null -ne $devKey) -and ($devKey.AllowDevelopmentWithoutDevLicense -eq 1)
    if (-not $devEnabled) {
        Write-Host ""
        Write-Host "Developer Mode Windows belum aktif." -ForegroundColor Yellow
        Write-Host "Windows mewajibkan Developer Mode untuk mendaftarkan Sparse Package lokal."
        Write-Host "Membuka halaman Settings > For developers..."
        Start-Process "ms-settings:developers"
        Read-Host "Setelah mengaktifkan Developer Mode di Windows Settings, tekan Enter untuk melanjutkan"

        $devKey = Get-ItemProperty "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock" -ErrorAction SilentlyContinue
        $devEnabled = ($null -ne $devKey) -and ($devKey.AllowDevelopmentWithoutDevLicense -eq 1)
        if (-not $devEnabled) {
            throw "Developer Mode masih nonaktif. Aktifkan Developer Mode lalu jalankan ulang Daftar-Notifikasi.cmd."
        }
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

    Write-Host ""
    Write-Host "Mendaftarkan Sparse Package dari $PSScriptRoot ke $ExternalLocation..."
    Add-AppxPackage -Register (Join-Path $PSScriptRoot "AppxManifest.xml") -ExternalLocation $ExternalLocation

    $pkg = Get-AppxPackage -Name "LilyLand.DesktopShell" -ErrorAction SilentlyContinue
    if ($null -eq $pkg) {
        throw "Registrasi selesai tetapi paket LilyLand.DesktopShell tidak ditemukan."
    }

    Write-Host ""
    Write-Host "BERHASIL: $($pkg.PackageFullName) terdaftar." -ForegroundColor Green
    Write-Host "Tutup lalu jalankan ulang lily-land.exe agar izin notifikasi aktif."
    Write-Host "Tips meredam popup ganda: Settings > System > Notifications > pilih app > matikan banner."
} catch {
    Write-Host ""
    Write-Host "ERROR: $_" -ForegroundColor Red
    exit 1
}
