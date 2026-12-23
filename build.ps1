<#
.SYNOPSIS
Builds Evail's DriveHUD from source: drivehud.dll, a mod for the mods folder of vodka and larp-more-better.

.DESCRIPTION
1. Builds the DriveHUD mod (evail\mods\examples\speedometer): the part that runs in the game.
2. Builds drivehud.dll (drivehud\), which carries that mod. When vodka starts, drivehud.dll waits
   for the game, checks its build in memory, links the mod into it and draws the HUD.

Result: out\drivehud.dll. Put it in the mods folder of vodka (beside vodka.exe) or larp-more-better (beside larp-launcher.exe).

With -Release it makes the ready-made download as well: out\evail-drivehud-<Version>.zip with
install.cmd, uninstall.cmd, files\drivehud.dll and files\setup.ps1.
Run it from a folder outside your user folder (such as C:\vodka-evail): the DLL names the folder it
was built in, and the download is refused if that is your user folder.

Needs: Rust (rustup, stable toolchain, target x86_64-pc-windows-msvc) and the Visual Studio Build
Tools with the C++ workload (for MinHook). A few minutes and about 2 GB of free disk.

.PARAMETER Release
Make the ready-made download (the zip on the Releases page) too.

.PARAMETER Version
The DriveHUD version written into the download's name and text.

.EXAMPLE
.\build.ps1

.EXAMPLE
.\build.ps1 -Release -Version v2.1.2
#>
param(
    [switch]$Release,
    [string]$Version = 'v2.1.2'
)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$out = Join-Path $here 'out'

function Step($text) { Write-Host "`n== $text" -ForegroundColor Cyan }
# SHA256 by .NET (Get-FileHash and Compress-Archive are missing when Windows PowerShell is started
# from PowerShell 7, which hands it its own module path).
function Get-Sha256([string]$file) {
    $sha = [Security.Cryptography.SHA256]::Create(); $s = [IO.File]::OpenRead($file)
    try { -join ($sha.ComputeHash($s) | ForEach-Object { $_.ToString('x2') }) } finally { $s.Dispose(); $sha.Dispose() }
}
# Rust writes source paths into the programs (panic messages): these flags put short names in place
# of your user folder, Cargo's folder and this folder, so a DLL you share does not name your user folder.
# The last match wins, so the most specific comes last.
function Remap-Flags {
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
    $rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $env:USERPROFILE '.rustup' }
    @("--remap-path-prefix=$env:USERPROFILE=~", "--remap-path-prefix=$rustupHome=rustup",
      "--remap-path-prefix=$cargoHome=cargo", "--remap-path-prefix=$here=vodka-evail")
}
# How often a path is in a program (ASCII or UTF-16).
function Count-Path([string]$file, [string]$path) {
    $bytes = [IO.File]::ReadAllBytes($file)
    $n = 0
    foreach ($t in [Text.Encoding]::ASCII.GetString($bytes), [Text.Encoding]::Unicode.GetString($bytes)) {
        $n += ([regex]::Matches($t, [regex]::Escape($path), 'IgnoreCase')).Count
    }
    $n
}
function Run([string]$what, [scriptblock]$cmd) {
    # Cargo writes its progress to stderr: only the exit code tells a failure.
    $ErrorActionPreference = 'Continue'
    & $cmd
    if ($LASTEXITCODE -ne 0) { throw "$what failed (exit $LASTEXITCODE)" }
}

foreach ($tool in 'cargo', 'rustup') {
    if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) { throw "$tool is not installed (see README.md)" }
}
Run 'rustup target add' { rustup target add x86_64-pc-windows-msvc }
New-Item -ItemType Directory -Force $out | Out-Null

Step 'Building the DriveHUD mod'
$mod = Join-Path $here 'evail\mods\examples\speedometer'
# The mod's own link flags are in its .cargo\config.toml; --config adds the path flags to them.
$modFlags = 'target.x86_64-pc-windows-msvc.rustflags=[' + ((Remap-Flags | ForEach-Object { "'$_'" }) -join ', ') + ']'
Push-Location $mod
try { Run 'cargo build (mod)' { cargo build --release --locked --config $modFlags } } finally { Pop-Location }

Step 'Building drivehud.dll'
# drivehud.dll carries the mod just built and its settings.
$env:DRIVEHUD_MOD_DLL = Join-Path $mod 'target\x86_64-pc-windows-msvc\release\zrox_speedometer.dll'
$env:DRIVEHUD_MOD_CONFIG = Join-Path $mod 'zrox.toml'
# Only the .pdb's file name (not its folder) is written into the DLL.
Remove-Item env:RUSTFLAGS -ErrorAction SilentlyContinue
$env:CARGO_ENCODED_RUSTFLAGS = (@('-Clink-arg=/PDBALTPATH:%_PDB%') + (Remap-Flags)) -join [char]0x1f
Push-Location (Join-Path $here 'drivehud')
try { Run 'cargo build (drivehud)' { cargo build --release --locked --lib --target x86_64-pc-windows-msvc } } finally { Pop-Location }
Remove-Item env:DRIVEHUD_MOD_DLL, env:DRIVEHUD_MOD_CONFIG, env:CARGO_ENCODED_RUSTFLAGS
$dll = Join-Path $out 'drivehud.dll'
Copy-Item (Join-Path $here 'drivehud\target\x86_64-pc-windows-msvc\release\drivehud.dll') $dll -Force

if (-not $Release) {
    Step 'Done'
    "out\drivehud.dll is ready. Copy it into the mods folder of vodka or larp-more-better"
    "(make the folder if it is not there), then start the game as usual: the speedometer shows in a vehicle,"
    "and F3 (or right stick held in, then d-pad down) opens its menu."
    return
}

Step 'Making the download'
# Your user folder (and so your Windows name) must not be in a program you share.
$mine = Count-Path $dll $env:USERPROFILE
if ($mine) { throw "drivehud.dll holds your user folder $mine times: build from a folder outside it (such as C:\vodka-evail)" }
"drivehud.dll: your user folder 0 times, this folder $(Count-Path $dll $here) times"
$name = "evail-drivehud-$Version"
$dir = Join-Path $out $name
if (Test-Path $dir) { Remove-Item $dir -Recurse -Force }
New-Item -ItemType Directory $dir | Out-Null
# install.cmd and uninstall.cmd on top, what they use in files\.
$files = Join-Path $dir 'files'
New-Item -ItemType Directory $files | Out-Null
Copy-Item $dll $files
Copy-Item (Join-Path $here 'LICENSE') (Join-Path $dir 'LICENSE.txt')
Copy-Item (Join-Path $here 'drivehud\minhook\LICENSE.txt') (Join-Path $dir 'LICENSE-MinHook.txt')
$inst = Join-Path $here 'install'
foreach ($f in @(('install.cmd', $dir), ('uninstall.cmd', $dir), ('setup.ps1', $files))) {
    $t = [IO.File]::ReadAllText((Join-Path $inst $f[0])).Replace("`r`n", "`n").Replace("`n", "`r`n").Replace('@VERSION@', $Version)
    # ASCII: Windows' own PowerShell reads a file without a byte order mark in the PC's code page.
    if ($t -match '[^\x00-\x7F]') { throw "$($f[0]) has characters outside ASCII" }
    [IO.File]::WriteAllText((Join-Path $f[1] $f[0]), $t)
}
$txt = @"
Evail's DriveHUD $Version
A speedometer in four styles, your GPS route, a key panel and a small settings menu (F3), for GTA VI in
vodka and larp-more-better. It is a mod in their mods folder: it replaces none of their files, works beside
other mods, and goes on working after an update.

INSTALL
1. Install vodka or larp-more-better, and check that the game runs.
   DriveHUD is made for the game's build 1.0.2.1 and tested with vodka v0.8.1 and v0.9.0 and
   larp-more-better v0.8.1.
2. Unzip this download to a folder, and double-click install.cmd.
   It finds vodka and larp-more-better (or asks for the folder) and puts drivehud.dll in the mods folder.
   Coming from DriveHUD 1.x? It also puts vodka's own vodka.exe back and deletes evail.bin.
   Your keys and settings stay.
3. Start the game as usual and get in a vehicle: the speedometer shows. F3 opens its menu
   (on a controller: hold the right stick in FIRST, then press d-pad down). Style, Position and Size
   in the menu change how it looks, move it and make it bigger or smaller.
   Another key for the menu: go to its Menu key row, press Enter and then the key you want.

BY HAND
Copy files\drivehud.dll into the mods folder (make it if it is not there). For vodka that is beside
vodka.exe, for larp-more-better beside larp-launcher.exe.
Coming from DriveHUD 1.x: also rename vodka.exe.original back to vodka.exe, and delete evail.bin.

TURN OFF OR REMOVE
The launcher's Mods tab turns DriveHUD off and on. uninstall.cmd takes it out of the mods folder.

IF SOMETHING DOES NOT WORK
Send DriveHUD.log from the mods folder: https://github.com/evaildev/vodka-evail/issues/new/choose

ABOUT THESE FILES
install.cmd, uninstall.cmd  start files\setup.ps1, plain text you can read. It needs no administrator
                            rights and changes only the folder of vodka or larp-more-better.
files\drivehud.dll          DriveHUD, built from source with build.ps1 in the repository below.
                            It reads the game in memory: no game files are in this download.
SHA256SUMS.txt              checksums of the files.
Source, build script and licence (GPL-3.0-or-later): https://github.com/evaildev/vodka-evail
MinHook (BSD-2-Clause) is built into drivehud.dll: LICENSE-MinHook.txt.
Not affiliated with Rockstar Games or Take-Two Interactive.
"@
[IO.File]::WriteAllText((Join-Path $dir 'INSTALL.txt'), ($txt.Replace("`r`n", "`n").Replace("`n", "`r`n")))
$sums = Get-ChildItem $dir -File -Recurse | Sort-Object FullName | ForEach-Object { '{0}  {1}' -f (Get-Sha256 $_.FullName), $_.FullName.Substring($dir.Length + 1) }
[IO.File]::WriteAllText((Join-Path $dir 'SHA256SUMS.txt'), (($sums -join "`r`n") + "`r`n"))
$zip = "$dir.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }
Add-Type -AssemblyName System.IO.Compression.FileSystem
[IO.Compression.ZipFile]::CreateFromDirectory($dir, $zip, [IO.Compression.CompressionLevel]::Optimal, $true)
Step 'Done'
"$zip is ready, with SHA256 $(Get-Sha256 $zip)."
