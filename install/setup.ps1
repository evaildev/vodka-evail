# Installs or removes Evail's DriveHUD. Started by install.cmd and uninstall.cmd; works with the
# PowerShell that comes with Windows. It changes nothing outside the folder of vodka or
# larp-more-better and needs no administrator rights.
#
#   install:   looks for vodka and larp-more-better (or asks for the folder) and puts drivehud.dll in
#              the mods folder there, as other mods go. The port's own files are not changed. Run it
#              again to update.
#              Coming from DriveHUD 1.x (which replaced vodka.exe): puts vodka's own vodka.exe back
#              from vodka.exe.original and deletes evail.bin. Your keys and settings stay.
#   uninstall: takes drivehud.dll, and the folder and log it makes, out of the mods folder.
#
# A path can be given too (or dropped on install.cmd): the folder of vodka or larp-more-better. -Yes
# answers the questions with what was found.
param(
    [Parameter(Mandatory)][ValidateSet('install', 'uninstall')][string]$Do,
    [switch]$Yes,
    [Parameter(ValueFromRemainingArguments)][string[]]$Paths
)
$ErrorActionPreference = 'Stop'
$Version = '@VERSION@'
$Dll = 'drivehud.dll'
# Where it was turned off in the launcher's Mods tab (it renames the file).
$OffNames = @("$Dll.off", "$Dll.disabled")
# Only the vodka.exe of DriveHUD 1.x has this text in it.
$Mark = 'evail-keys.ini'

# A message for the player, without PowerShell's own red wall of text.
function Stop-Here([string]$text) { throw [InvalidOperationException]::new($text) }
function Say([string]$text, [string]$color = 'Gray') { Write-Host $text -ForegroundColor $color }

function Ask-YesNo([string]$question) {
    if ($Yes) { return $true }
    (Read-Host "$question [y/N]").Trim() -match '^(y|yes)$'
}

# Whether `path` is a folder that is there. (Join-Path stops the script for a path on a drive that
# is gone, such as the target of an old shortcut or a disk that was unplugged.)
function Test-Folder([string]$path) {
    if (-not $path) { return $false }
    try { Test-Path -LiteralPath $path -PathType Container -ErrorAction Stop } catch { $false }
}

# Whether `file` is the vodka.exe of DriveHUD 1.x (and not vodka's own).
function Test-OldDriveHud([string]$file) {
    if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { return $false }
    $text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($file))
    $text.IndexOf($Mark, [StringComparison]::Ordinal) -ge 0
}

function Test-File([string]$folder, [string]$name) { Test-Path -LiteralPath (Join-Path $folder $name) -PathType Leaf }

# The port in `path` (a folder, or a file in it): what it is, its folder as shown, the folder the game
# program is in, the mods folder DriveHUD goes in, and another one the port looks in too.
#   vodka:            vodka.exe, there or in bin. It loads the mods folder beside vodka.exe.
#   larp-more-better: larp-launcher.exe (or lmb.toml) with bin\larp.exe. It loads mods beside the
#                     launcher first, then bin\mods.
function Get-Port([string]$path) {
    if (-not $path) { return $null }
    $path = $path.Trim().Trim('"').TrimEnd('\')
    if ($path -match ':$') { $path += '\' }
    if (Test-Path -LiteralPath $path -PathType Leaf -ErrorAction SilentlyContinue) { $path = Split-Path -LiteralPath $path }
    if (-not (Test-Folder $path)) { return $null }
    $path = (Get-Item -LiteralPath $path -Force).FullName
    foreach ($d in $path, (Join-Path $path 'bin')) {
        if ((Test-Folder $d) -and (Test-File $d 'vodka.exe')) {
            return [pscustomobject]@{ Kind = 'vodka'; Name = 'vodka'; Folder = $d; Game = $d; Mods = (Join-Path $d 'mods'); Other = $null }
        }
    }
    $up = if ((Split-Path -Leaf $path) -in 'bin', 'mods') { Split-Path -LiteralPath $path }
    foreach ($d in $path, $up) {
        if (-not $d -or -not (Test-Folder (Join-Path $d 'bin'))) { continue }
        if (((Test-File $d 'larp-launcher.exe') -or (Test-File $d 'lmb.toml')) -and (Test-File $d 'bin\larp.exe')) {
            return [pscustomobject]@{ Kind = 'lmb'; Name = 'larp-more-better'; Folder = $d; Game = (Join-Path $d 'bin'); Mods = (Join-Path $d 'mods'); Other = (Join-Path $d 'bin\mods') }
        }
    }
    $null
}

# The launcher's settings name the folder of vodka. They lie beside the launcher (portable) or in
# the user's settings folder.
function Read-Launcher([string[]]$folders) {
    foreach ($d in $folders) {
        if (-not (Test-Folder $d)) { continue }
        $file = Join-Path $d 'launcher-config.json'
        if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { continue }
        try { $c = [IO.File]::ReadAllText($file) | ConvertFrom-Json } catch { continue }
        if ($c.paths) { $c.paths }
    }
}

# vodka's launcher unzipped by hand and larp-more-better can be anywhere. Their folder is found by the
# launcher or the game running now, by a shortcut to one of them (desktop, Start menu), or by a look in
# the places such a download is unzipped to.
function Get-LikelyFolders {
    foreach ($p in @(Get-Process -Name 'vodka-launcher', 'vodka', 'larp-launcher', 'larp' -ErrorAction SilentlyContinue)) {
        $at = try { $p.Path } catch { $null }
        if ($at) { Split-Path -Parent $at }
    }
    $shell = try { New-Object -ComObject WScript.Shell } catch { $null }
    if ($shell) {
        $places = 'Desktop', 'CommonDesktopDirectory', 'Programs', 'CommonPrograms' | ForEach-Object { [Environment]::GetFolderPath($_) }
        foreach ($place in $places) {
            if (-not (Test-Folder $place)) { continue }
            foreach ($link in @(Get-ChildItem -LiteralPath $place -Filter '*.lnk' -Recurse -Depth 2 -ErrorAction SilentlyContinue)) {
                $target = try { $shell.CreateShortcut($link.FullName).TargetPath } catch { $null }
                if ($target -match '\\(vodka|vodka-launcher|larp|larp-launcher)\.exe$') { Split-Path -Parent $target }
            }
        }
    }
    $roots = @([Environment]::GetFolderPath('Desktop'), (Join-Path $env:USERPROFILE 'Downloads'), [Environment]::GetFolderPath('MyDocuments'))
    foreach ($drive in [IO.DriveInfo]::GetDrives()) {
        if ($drive.DriveType -ne 'Fixed' -or -not $drive.IsReady) { continue }
        $roots += $drive.RootDirectory.FullName
        $roots += Join-Path $drive.RootDirectory.FullName 'Games'
    }
    # Windows' own folders hold no games, and are big.
    $skip = 'Windows', 'ProgramData', 'Users', 'Recovery', 'PerfLogs', 'System Volume Information', '$Recycle.Bin', 'Config.Msi'
    foreach ($root in $roots) {
        if (-not (Test-Folder $root)) { continue }
        foreach ($d in @(Get-ChildItem -LiteralPath $root -Directory -ErrorAction SilentlyContinue)) {
            if ($d.Name -in $skip) { continue }
            foreach ($e in @($d) + @(Get-ChildItem -LiteralPath $d.FullName -Directory -ErrorAction SilentlyContinue)) {
                if ((Test-File $e.FullName 'larp-launcher.exe') -or (Test-File $e.FullName 'vodka-launcher.exe') -or (Test-File $e.FullName 'vodka.exe')) { $e.FullName }
            }
        }
    }
}

function Select-Folder([string]$title) {
    Add-Type -AssemblyName System.Windows.Forms
    $box = New-Object System.Windows.Forms.FolderBrowserDialog
    $box.Description = $title
    $box.ShowNewFolderButton = $false
    $top = New-Object System.Windows.Forms.Form -Property @{ TopMost = $true }
    if ($box.ShowDialog($top) -eq 'OK') { $box.SelectedPath }
}

# The ports on this PC, the one in use first.
function Get-Ports {
    $reg = (Get-ItemProperty -Path 'HKCU:\Software\VODKA' -ErrorAction SilentlyContinue).InstallDir
    $likely = @(Get-LikelyFolders | Select-Object -Unique)
    $at = @()
    # The vodka.exe the launcher starts comes first of vodka's: it is the one in use.
    foreach ($l in @(Read-Launcher (@((Join-Path $env:APPDATA 'app.skuza.vodka'), $reg) + $likely))) { $at += $l.larpExe }
    $at += $reg, (Join-Path $env:LOCALAPPDATA 'VODKA')
    $at += $likely
    $seen = @()
    foreach ($p in $at) {
        $port = Get-Port $p
        if ($port -and $port.Folder -notin $seen) { $seen += $port.Folder; $port }
    }
}

# The ports to work on: those named, or those found that the player says yes to.
function Find-Ports {
    if ($Paths) {
        foreach ($p in $Paths) {
            $port = Get-Port $p
            # A folder given that is no port's: say so, never go on to another one.
            if (-not $port) { Stop-Here "Neither vodka nor larp-more-better is in $p. Nothing was changed." }
            $port
        }
        return
    }
    $found = @(Get-Ports)
    if ($Do -eq 'uninstall') { $found = @($found | Where-Object { Test-Installed $_ }) }
    if ($found) {
        if ($Yes) { return $found }
        Say 'Found:' White
        for ($i = 0; $i -lt $found.Count; $i++) { Say ('  {0}  {1,-17} {2}' -f ($i + 1), $found[$i].Name, $found[$i].Folder) White }
        $what = if ($found.Count -eq 1) { 'Press Enter to use it, or N to choose another folder' } else { 'Press Enter for all of them, a number for one, or N to choose another folder' }
        while ($true) {
            $answer = (Read-Host $what).Trim()
            if ($answer -match '^(y|yes)?$') { return $found }
            if ($answer -match '^n') { break }
            if ($answer -match '^\d{1,3}$' -and [int]$answer -ge 1 -and [int]$answer -le $found.Count) { return $found[[int]$answer - 1] }
        }
    }
    if ($Yes) { Stop-Here 'No folder of vodka or larp-more-better found. Give its path: install.cmd "D:\path\to\the\folder"' }
    while ($true) {
        Say 'Choose the folder of vodka (vodka.exe is in it) or larp-more-better (larp-launcher.exe is in it) in the window that opens.' White
        $chosen = Select-Folder 'The folder of vodka (vodka.exe) or larp-more-better (larp-launcher.exe)'
        if (-not $chosen) { Stop-Here 'No folder chosen. Nothing was changed.' }
        $port = Get-Port $chosen
        if ($port) { return $port }
        Say "Neither vodka nor larp-more-better is in $chosen" Yellow
    }
}

function Assert-NotRunning($port) {
    $names = if ($port.Kind -eq 'vodka') { 'vodka' } else { 'larp', 'larp-znver*', 'larp-alderlake*' }
    foreach ($p in @(Get-Process -Name $names -ErrorAction SilentlyContinue)) {
        $at = try { $p.Path } catch { $null }
        if (-not $at -or (Split-Path -Parent $at) -eq $port.Game) { Stop-Here 'The game is running. Close it first, then run this again.' }
    }
}

# DriveHUD's own files in the mods folder `mods`: the DLL (turned off or not) and its log.
function Get-OwnFiles([string]$mods, [switch]$DllOnly) {
    if (-not (Test-Folder $mods)) { return }
    $names = @($Dll) + $OffNames
    if (-not $DllOnly) { $names += 'DriveHUD.log' }
    foreach ($n in $names) { if (Test-File $mods $n) { Join-Path $mods $n } }
}

# Whether DriveHUD, 1.x too, is in the port.
function Test-Installed($port) {
    foreach ($m in $port.Mods, $port.Other) {
        if ($m -and (@(Get-OwnFiles $m -DllOnly) -or (Test-Folder (Join-Path $m 'drivehud')))) { return $true }
    }
    $port.Kind -eq 'vodka' -and ((Test-OldDriveHud (Join-Path $port.Game 'vodka.exe')) -or (Test-File $port.Game 'evail.bin'))
}

# Takes DriveHUD's files out of the mods folder `mods`, and the folder it makes for the part of it that
# runs in the game (only that part is in it).
function Remove-Own([string]$mods) {
    foreach ($f in @(Get-OwnFiles $mods)) { Remove-Item -LiteralPath $f -Force }
    $folder = Join-Path $mods 'drivehud'
    if (Test-Folder $folder) {
        Get-ChildItem -LiteralPath $folder -File -Filter 'zrox_speedometer*.dll' | Remove-Item -Force
        if (-not (Get-ChildItem -LiteralPath $folder -Force)) { Remove-Item -LiteralPath $folder -Force }
    }
}

# The menu key the player has: the line in evail-keys.ini, or F3.
function Get-MenuKey([string]$game) {
    $play = if ((Split-Path -Leaf $game) -eq 'bin') { Split-Path -LiteralPath $game } else { $game }
    $file = Join-Path $play 'evail-keys.ini'
    if (Test-Path -LiteralPath $file -PathType Leaf) {
        foreach ($line in [IO.File]::ReadAllLines($file)) { if ($line -match '^\s*menu key\s*=\s*(\S+)') { return $Matches[1] } }
    }
    'F3'
}

# What DriveHUD 1.x put in the vodka folder: its vodka.exe (vodka's own back, when it was kept) and evail.bin.
function Remove-OldDriveHud([string]$vodka) {
    $exe = Join-Path $vodka 'vodka.exe'
    $kept = Join-Path $vodka 'vodka.exe.original'
    $bin = Join-Path $vodka 'evail.bin'
    if (Test-OldDriveHud $exe) {
        if ((Test-Path -LiteralPath $kept -PathType Leaf) -and -not (Test-OldDriveHud $kept)) {
            Move-Item -LiteralPath $kept -Destination $exe -Force
            Say "vodka's own vodka.exe is back (DriveHUD 1.x had replaced it)."
        } else {
            Say "vodka.exe is still the one from DriveHUD 1.x (there is no vodka.exe.original to put back)." Yellow
            Say "It works as it is. To get vodka's own back, install or update vodka in its launcher." Yellow
        }
    }
    if (Test-Path -LiteralPath $bin -PathType Leaf) {
        Remove-Item -LiteralPath $bin -Force
        Say 'evail.bin (from DriveHUD 1.x) is deleted: it is not needed any more.'
    }
}

function Install-Into($port, [string]$new) {
    Assert-NotRunning $port
    # The port loads every .dll in this folder, as it does other mods.
    $mods = $port.Mods
    New-Item -ItemType Directory -Force -Path $mods | Out-Null
    $target = Join-Path $mods $Dll
    $off = $false
    $before = @(Get-OwnFiles $mods -DllOnly)
    # larp-more-better looks in two folders: a DriveHUD in the other one moves here.
    $elsewhere = if ($port.Other) { @(Get-OwnFiles $port.Other -DllOnly) } else { @() }
    if (-not (Test-File $mods $Dll)) {
        $old = @($before) + @($elsewhere) | Select-Object -First 1
        if ($old -and (Split-Path -Leaf $old) -ne $Dll) {
            $off = $true
            $target = Join-Path $mods (Split-Path -Leaf $old)
        }
    }
    # The new file beside the old one first: if the copy fails, nothing has been changed.
    $tmp = "$target.new"
    try {
        Copy-Item -LiteralPath $new -Destination $tmp -Force
        Move-Item -LiteralPath $tmp -Destination $target -Force
    } finally {
        if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Force }
    }
    Say "DriveHUD $Version is in $mods"
    if ($elsewhere) {
        Remove-Own $port.Other
        Say "The one in $($port.Other) is taken out: one is enough."
    }
    if ($port.Kind -eq 'vodka') { Remove-OldDriveHud $port.Game }
    if ($off) { Say "It is turned off in the launcher's Mods tab: turn it on there to use it." Yellow }
}

function Install-DriveHud {
    $new = Join-Path $PSScriptRoot $Dll
    if (-not (Test-Path -LiteralPath $new -PathType Leaf)) { Stop-Here "$Dll is missing. Unzip the whole download to a folder first, and check that your antivirus did not take it." }
    $ports = @(Find-Ports)
    foreach ($port in $ports) { Install-Into $port $new }
    $names = @($ports | ForEach-Object { $_.Name } | Select-Object -Unique) -join ' or '
    $keys = @($ports | ForEach-Object { Get-MenuKey $_.Game } | Select-Object -Unique) -join ' or '
    Say ''
    Say "Done. Start $names as usual and get in a vehicle: the speedometer shows." Green
    Say "$keys opens the menu (on a controller: hold the right stick in, then press d-pad down)." Green
    Say "It works beside other mods, and goes on working after an update. The launcher's Mods tab turns it on and off."
    Say 'uninstall.cmd takes it out again.'
}

function Uninstall-DriveHud {
    $ports = @(Find-Ports)
    foreach ($port in $ports) {
        if (-not (Test-Installed $port)) { Stop-Here "DriveHUD is not in $($port.Folder). Nothing was changed." }
        Assert-NotRunning $port
    }
    if (-not (Ask-YesNo "Take DriveHUD out of $(@($ports | ForEach-Object { $_.Folder }) -join ' and ') ?")) { Stop-Here 'Nothing was changed.' }
    foreach ($port in $ports) {
        foreach ($m in $port.Mods, $port.Other) { if ($m) { Remove-Own $m } }
        Say "DriveHUD is out of $($port.Folder)"
        if ($port.Kind -eq 'vodka') { Remove-OldDriveHud $port.Game }
    }
    # Where the part that runs in the game and the log are when the mods folder could not be written in.
    $spare = [IO.Path]::Combine($env:LOCALAPPDATA, 'DriveHUD')
    if (Test-Folder $spare) {
        Get-ChildItem -LiteralPath $spare -File | Where-Object { $_.Name -like 'zrox_speedometer*.dll' -or $_.Name -eq 'DriveHUD.log' } | Remove-Item -Force
        if (-not (Get-ChildItem -LiteralPath $spare -Force)) { Remove-Item -LiteralPath $spare -Force }
    }
    Say ''
    Say 'Done. Your keys stay in evail-keys.ini and your settings in the game folder and mods\drivehud, if you install it again.' Green
}

$code = 0
Say ''
Say "Evail's DriveHUD $Version" Cyan
Say ''
try {
    if ($Do -eq 'install') { Install-DriveHud } else { Uninstall-DriveHud }
} catch [InvalidOperationException] {
    Say ''; Say $_.Exception.Message Yellow; $code = 1
} catch {
    Say ''; Say "It stopped: $($_.Exception.Message)" Red
    Say 'If it says that access is denied: close the game and its launcher, and try again.' Yellow
    $code = 1
}
exit $code
