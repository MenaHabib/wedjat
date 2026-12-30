# SPDX-License-Identifier: AGPL-3.0-only
# Copyright (C) 2026 Mena Nabil Habib
#
# Tries an installer on a real Windows computer: installs a released version, uses it, updates it
# with a newer installer while it runs, installs the newer one again for everyone, and uninstalls it.
# For test machines only, with administrator rights: it changes the installed Wedjat.
#
#   packaging/windows/try.ps1 -Old old-setup.exe -New new-setup.exe -Version 1.0.0 -Pictures FOLDER
param(
  [Parameter(Mandatory)] [string] $Old,
  [Parameter(Mandatory)] [string] $New,
  [Parameter(Mandatory)] [string] $Version,
  [Parameter(Mandatory)] [string] $Pictures
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$failed = 0
$app = Join-Path $env:LOCALAPPDATA 'Programs\Wedjat'
$cli = Join-Path $app 'wedjat-cli.exe'
New-Item -ItemType Directory -Force $Pictures | Out-Null

function Check([string] $what, [scriptblock] $test) {
  try { $answer = & $test } catch { $answer = "error: $_" }
  if ($answer -eq $true) { Write-Host "ok      $what" }
  else { Write-Host "FAILED  $what ($answer)"; $script:failed++ }
}
function Search { (& $cli @args 2>&1 | Out-String) }
function Picture([string] $name) {
  Add-Type -AssemblyName System.Windows.Forms, System.Drawing
  $size = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $picture = New-Object System.Drawing.Bitmap $size.Width, $size.Height
  $canvas = [System.Drawing.Graphics]::FromImage($picture)
  $canvas.CopyFromScreen(0, 0, 0, 0, $picture.Size)
  $picture.Save((Join-Path $Pictures "$name.png"))
}
function Window { Get-Process wedjat -ErrorAction SilentlyContinue | Where-Object MainWindowHandle -ne 0 }
function Wait-For([int] $seconds, [scriptblock] $test) {
  foreach ($i in 1..($seconds * 2)) { if (& $test) { return $true }; Start-Sleep -Milliseconds 500 }
  $false
}

# Files to find. The long path has more than 260 characters.
$base = Join-Path $env:TEMP 'wedjat-try'
Remove-Item "\\?\$base" -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory $base | Out-Null
Set-Content "$base\plain.txt" 'a needle here'
[IO.File]::WriteAllText("$base\عربي.txt", 'مرحبا needle')
[IO.File]::WriteAllBytes("$base\program.bin", [byte[]](0, 1, 2, 255) + [Text.Encoding]::Unicode.GetBytes('needle') + [byte[]](0, 0, 128, 129))
$deep = $base
foreach ($i in 1..12) { $deep = Join-Path $deep ('folder-with-a-long-name-' + $i) }
[IO.Directory]::CreateDirectory("\\?\$deep") | Out-Null
[IO.File]::WriteAllText("\\?\$deep\deep.txt", 'a needle far down')
Set-Content "$base\hidden.txt" 'a needle, hidden'
(Get-Item "$base\hidden.txt").Attributes = 'Hidden,Archive'

Write-Host '--- the released version, installed only for the user'
# Versions before 1.0.1 always install only for the user, and take no notice of "/CURRENTUSER".
Start-Process $Old '/S', '/CURRENTUSER' -Wait
Check 'installed' { (Search --version) -match '^Wedjat \d' }
Write-Host ('        ' + (Search --version).Trim())
Check 'finds text, also UTF-16 and Arabic file names' {
  $found = Search --text needle $base
  $found.Contains('plain.txt') -and $found.Contains('program.bin') -and $found.Contains('عربي.txt')
}
Check "finds files with paths of $("$deep\deep.txt".Length) characters" { (Search --text needle $base).Contains('deep.txt') }
Check 'finds files by a long path given as the folder' { (Search --text needle $deep).Contains('deep.txt') }
Check 'finds bytes' { (Search --text-type hex --text '80 81' "$base\program.bin").Contains('program.bin') }
Check 'copies hidden files with their attributes' {
  $to = "$base-copy"; Remove-Item $to -Recurse -Force -ErrorAction SilentlyContinue
  Search --name hidden.txt --copy-to $to --keep-attributes $base | Out-Null
  $copy = Get-ChildItem $to -Recurse -Force -Filter hidden.txt
  "$($copy.Attributes)".Contains('Hidden')
}
Check 'searches a network folder' {
  $share = "\\localhost\$($base.Substring(0, 1))`$$($base.Substring(2))"
  (Search --text needle $share).Contains('plain.txt')
}
Check 'recognises text with the Tesseract that came along' { (Search --list-ocr-langs).Contains('ara') }
Check 'is in the Explorer menu' { Test-Path 'HKCU:\Software\Classes\Directory\shell\Wedjat' }

Start-Process (Join-Path $app 'wedjat.exe') "--text needle --start `"$base`""
Check 'opens its window' { Wait-For 30 { Window } }
Start-Sleep 6
Picture 'old'

Write-Host '--- the update, while Wedjat runs'
$installer = Start-Process $New '/S', '/UPDATE' -PassThru
Start-Sleep 4
Check 'waits until Wedjat is closed' { -not $installer.HasExited }
Get-Process wedjat | ForEach-Object { $_.CloseMainWindow() | Out-Null }
Check 'closes when asked to' { Wait-For 15 { -not (Get-Process wedjat -ErrorAction SilentlyContinue) -or $installer.HasExited } }
Check 'the installer ends' { $installer.WaitForExit(120000) }
Check "is version $Version now" { (Search --version).Trim() -eq "Wedjat $Version" }
Check 'Wedjat is open again' { Wait-For 30 { Window } }
Start-Sleep 6
Picture 'new'
Check 'still finds text' { (Search --text needle $base).Contains('deep.txt') }

$listed = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\Wedjat'
$all = Join-Path $env:ProgramFiles 'Wedjat'
$entry = Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs\Wedjat.lnk'
Write-Host '--- installing again over the copy for the user: it stays where it is'
Get-Process wedjat -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep 2
Get-Process wedjat* -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "        still running: $($_.Name) $($_.Id)" }
$run = Start-Process $New '/S' -Wait -PassThru
Check 'the installer ends well' { if ($run.ExitCode -eq 0) { $true } else { "exit code $($run.ExitCode)" } }
Check 'is in the same folder, still only for the user' {
  (Test-Path (Join-Path $app 'wedjat.exe')) -and (Test-Path "HKCU:\$listed") -and
  -not (Test-Path (Join-Path $all 'wedjat.exe')) -and -not (Test-Path "HKLM:\$listed")
}
Check "is version $Version" { (Search --version).Trim() -eq "Wedjat $Version" }

Write-Host '--- moving it to Program Files, for everyone'
$run = Start-Process $New '/S', '/ALLUSERS' -Wait -PassThru
Check 'the installer ends well' { if ($run.ExitCode -eq 0) { $true } else { "exit code $($run.ExitCode)" } }
Check 'is in Program Files' { Test-Path (Join-Path $all 'wedjat.exe') }
Check 'the copy for the user is gone' {
  -not (Test-Path (Join-Path $app 'wedjat.exe')) -and -not (Test-Path "HKCU:\$listed")
}
Check 'is listed among the programs for everyone' { Test-Path "HKLM:\$listed" }
$cli = Join-Path $all 'wedjat-cli.exe'
Check "is version $Version" { (Search --version).Trim() -eq "Wedjat $Version" }
Check 'is in the Explorer menu for everyone' { Test-Path 'HKLM:\Software\Classes\Directory\shell\Wedjat' }
Check 'is in the Start menu for everyone' { Test-Path $entry }
Check 'finds text' { (Search --text needle $base).Contains('deep.txt') }

Write-Host '--- the same version once more'
$run = Start-Process $New '/S' -Wait -PassThru
Check 'the installer ends well' { if ($run.ExitCode -eq 0) { $true } else { "exit code $($run.ExitCode)" } }
Check "is still version $Version, once" {
  (Search --version).Trim() -eq "Wedjat $Version" -and -not (Test-Path (Join-Path $app 'wedjat.exe'))
}

Write-Host '--- only for the user, while it is there for everyone'
$run = Start-Process $New '/S', '/CURRENTUSER' -Wait -PassThru
Check 'is refused' { $run.ExitCode -eq 6 -and -not (Test-Path (Join-Path $app 'wedjat.exe')) }

Write-Host '--- the end'
Get-Process wedjat -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep 2
Start-Process (Join-Path $all 'uninstall.exe') '/S' -Wait
Check 'leaves no programs behind' { Wait-For 30 { -not (Test-Path (Join-Path $all 'wedjat.exe')) } }
Check 'leaves no menu entry behind' {
  -not (Test-Path 'HKCU:\Software\Classes\Directory\shell\Wedjat') -and
  -not (Test-Path 'HKLM:\Software\Classes\Directory\shell\Wedjat')
}
Check 'is not listed any more' { -not (Test-Path "HKLM:\$listed") -and -not (Test-Path $entry) }

Write-Host '--- installing after uninstalling: the usual folder'
$run = Start-Process $New '/S' -Wait -PassThru
Check 'is in Program Files' { $run.ExitCode -eq 0 -and (Test-Path (Join-Path $all 'wedjat.exe')) }
Start-Process (Join-Path $all 'uninstall.exe') '/S' -Wait
Check 'is removed again' { Wait-For 30 { -not (Test-Path (Join-Path $all 'wedjat.exe')) } }

Write-Host '--- a folder of its own: installing again keeps it'
$own = Join-Path $env:SystemDrive 'WedjatElsewhere'
$run = Start-Process $New '/S', "/D=$own" -Wait -PassThru
Check 'is in the folder given' { $run.ExitCode -eq 0 -and (Test-Path (Join-Path $own 'wedjat.exe')) }
$run = Start-Process $New '/S' -Wait -PassThru
Check 'is still there, and only there' {
  $run.ExitCode -eq 0 -and (Test-Path (Join-Path $own 'wedjat.exe')) -and -not (Test-Path (Join-Path $all 'wedjat.exe'))
}
Start-Process (Join-Path $own 'uninstall.exe') '/S' -Wait
Check 'is removed from there' { Wait-For 30 { -not (Test-Path (Join-Path $own 'wedjat.exe')) } }
Remove-Item "\\?\$base", "$base-copy" -Recurse -Force -ErrorAction SilentlyContinue
if ($failed) { Write-Host "::error::$failed check(s) failed"; exit 1 }
Write-Host 'everything works'
