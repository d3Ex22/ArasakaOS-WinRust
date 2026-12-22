# Installs ArasakaOS in place of Explorer, the way WinRust's installer does for rust-explorer (src/install/explorer.rs):
# the files in %LOCALAPPDATA%\ArasakaOS and rs-shell as this user's shell through the "Custom User Interface" policy
# (HKCU\...\Policies\System\Shell, an admin's to write; Windows ignores HKCU Winlogon\Shell): Explorer never starts,
# rs-shell runs the Run keys and Startup folders, starts arasaka-shell and starts it again each time it dies, for ever: the
# session never goes back to Explorer. AutoRestartShell = 0 so Windows does not bring Explorer back.
# WinRust's task manager and settings app go to Program Files as its installer puts them (src/install/taskmgr.rs, tools.rs):
# rtaskmgr replaces taskmgr.exe through an IFEO Debugger, rust-settings answers the ms-settings: links the shell opens.
# The shell's key helper goes there too, run elevated by the arasaka-keys task when the user turns it on in the settings
# (see arasaka\shell\src\keys.rs) and by the arasaka-temp task for the processor's temperature (cpu_temp.rs),
# and rust-explorer, which an elevated app opening a folder starts: it restarts itself with the user's normal token.
# The user's settings live apart, in %LOCALAPPDATA%\ArasakaOS-Data: no step here touches them, -Remove included.
#   install.ps1            install or update, from target\release
#   install.ps1 -Remove    back to Explorer at the next sign-in
#   install.ps1 -Deploy    copy the files only (after a build); the Program Files apps are left to -Apps
#   install.ps1 -Apps      install or update the task manager and settings app only
param([switch]$Remove, [switch]$Deploy, [switch]$Apps, [switch]$Machine, [string]$Saved, [string]$User)
$ErrorActionPreference = 'Stop'
$me = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$dir = Join-Path $env:LOCALAPPDATA 'ArasakaOS'
$winlogon = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon'
$switch = 'HKCU:\Software\rs-shell'
$policy = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Policies\System'
$exes = 'arasaka-shell.exe', 'rs-shell.exe', 'reshell.exe', 'rust-explorer.exe', 'topbar.exe'
$src = Join-Path $PSScriptRoot '..\target\release'
# the real folder, not $env:ProgramFiles: a user variable of that name would send the elevated copies to a writable folder
$programFiles = [Environment]::GetFolderPath('ProgramFiles')
$tm = Join-Path $programFiles 'rtaskmgr'
$st = Join-Path $programFiles 'rust-settings'
# the shell's key helper and the file manager elevated apps open run elevated: from a folder only an admin can write,
# never from the user's own
$keys = Join-Path $programFiles 'ArasakaOS'
$appFiles = @{ $tm = 'rtaskmgr-win32.exe', 'rs-du.exe', 'debloat.exe'; $st = @('rust-settings.exe'); $keys = 'arasaka-shell.exe', 'rust-explorer.exe' }
$ifeo = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe'
# another replacement's Debugger (Process Explorer writes the same value), kept where WinRust's installer keeps it
$ifeoSaved = 'HKLM:\SOFTWARE\plugin-launcher\rtaskmgr-win32'
$menu = Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs'
# folders and drives any program opens go to our file manager, as WinRust's installer binds them: Explorer's own handler
# (DelegateExecute) starts a hidden Explorer for each folder window. Another file manager's binding is left alone.
$rx = Join-Path $keys 'rust-explorer.exe'
# RustyFiles, the file manager unless the user picks rust-explorer in the settings: its exe alone, built in the rustyfiles
# folder of this repository, its own workspace (no dialog DLL, shell guard, DirectLook nor updater: see RUSTYFILES-AUDIT.md)
$rf = Join-Path $keys 'rustyfiles.exe'
$rfSrc = Join-Path $PSScriptRoot '..\rustyfiles\target\release\rustyfiles.exe'
$verbs = 'Directory', 'Folder', 'Drive' | ForEach-Object { "HKCU:\Software\Classes\$_\shell\open\command" }
function Our-Verb([string]$k) { $v = "$((Get-ItemProperty $k -ErrorAction SilentlyContinue).'(default)')"; $v -like "*$rx*" -or $v -like "*$rf*" }
# RustyFiles' settings and theme, written by the shell before any folder opens in RustyFiles: without them its first start
# binds folders and Win+E to itself and keeps it running in the background. Run as the user, after the copy to Program Files.
function Ready-RustyFiles {
    $shell = @((Join-Path $dir 'arasaka-shell.exe'), (Join-Path $keys 'arasaka-shell.exe')) | Where-Object { Test-Path $_ } | Select-Object -First 1
    (Test-Path $rf) -and $shell -and (Start-Process $shell -ArgumentList '--rustyfiles' -Wait -PassThru -WindowStyle Hidden).ExitCode -eq 0
}
# the settings window's choice, read as the shell reads it: 1 is rust-explorer
function Files-Exe([bool]$ready) { if ($ready -and "$(Get-Content (Join-Path $env:APPDATA 'topbar-files-arasaka.txt') -ErrorAction SilentlyContinue)".Trim() -ne '1') { $rf } else { $rx } }
# what RustyFiles writes in HKCU itself (its archive handler and app registration on each start, its first start's Folder
# explore and Win+E bindings, the Recycle Bin and This PC open verbs it rewrites at each start while it is the folder
# handler): only what points to our copy. Run once RustyFiles is stopped and the folder verbs are gone.
function Remove-RustyFilesKeys {
    $c = 'HKCU:\Software\Classes'
    function Ours([string]$verb) { "$((Get-ItemProperty "$verb\command" -ErrorAction SilentlyContinue).'(default)')" -like "*$rf*" }
    if (Ours "$c\Folder\shell\explore") { Remove-Item "$c\Folder\shell\explore" -Recurse }
    $winE = "$c\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}"
    if (Ours "$winE\shell\opennewwindow") { Remove-Item $winE -Recurse }
    foreach ($clsid in '{645FF040-5081-101B-9F08-00AA002F954E}', '{20D04FE0-3AEA-1069-A2D8-08002B30309D}') {
        if (Ours "$c\CLSID\$clsid\shell\open") { Remove-Item "$c\CLSID\$clsid\shell\open" -Recurse }
    }
    # another program's folder handler RustyFiles stood in for ("use RustyFiles anyway") goes back; one of ours, gone with
    # this removal, does not
    $backup = 'HKCU:\Software\rustyfiles\FolderHandlerBackup'
    $b = Get-ItemProperty $backup -ErrorAction SilentlyContinue
    foreach ($h in @('Directory', 'ShellDefault', 'OpenCommand', 'Saved'), @('Drive', 'DriveShellDefault', 'DriveOpenCommand', 'DriveSaved')) {
        $class, $default, $open, $saved = $h
        $cmd = "$($b.$open)"
        if (-not $b.$saved -or -not $cmd -or $cmd -like "*$rx*" -or $cmd -like "*$rf*") { continue }
        New-Item "$c\$class\shell\open\command" -Force | Out-Null
        Set-ItemProperty "$c\$class\shell\open\command" '(default)' $cmd
        if ($b.$default) { Set-ItemProperty "$c\$class\shell" '(default)' $b.$default }
    }
    Remove-Item $backup -Recurse -ErrorAction SilentlyContinue
    if (-not (Ours "$c\rustyfiles.Archive\shell\open")) { return }
    Remove-Item "$c\rustyfiles.Archive" -Recurse
    foreach ($e in '.zip', '.7z', '.rar', '.tar', '.tgz', '.txz', '.tzst', '.tbz2', '.tbz', '.gz', '.bz2', '.xz', '.zst') {
        Remove-ItemProperty "$c\$e\OpenWithProgids" 'rustyfiles.Archive' -ErrorAction SilentlyContinue
    }
    $apps = 'HKCU:\Software\RegisteredApplications'
    if ((Get-ItemProperty $apps -ErrorAction SilentlyContinue).rustyfiles -eq 'Software\rustyfiles\Capabilities') { Remove-ItemProperty $apps rustyfiles }
    Remove-Item 'HKCU:\Software\rustyfiles\Capabilities' -Recurse -ErrorAction SilentlyContinue
    $app = Get-Item 'HKCU:\Software\rustyfiles' -ErrorAction SilentlyContinue
    if ($app -and $app.SubKeyCount -eq 0 -and $app.ValueCount -eq 0) { Remove-Item $app.PSPath }
}
# The window module (arasaka\winmod), loaded into the user's programs to animate and frame their windows, never into
# games: the shell loads it into what it starts, the arasaka-winfx task's watcher (arasaka\inject, elevated, run by the
# shell while the module is on) into the other programs the user starts or that show a window, elevated ones included,
# never into the system's processes, the helper processes of browsers, stores, launchers or what they start. Both load it only from this folder, owned by
# the administrators, and only with the SHA-256 written in the pin file here; packaged apps get read and execute on it.
$i686 = Join-Path $PSScriptRoot '..\target\i686-pc-windows-msvc\release'
$winfx = [ordered]@{
    'arasaka-inject.exe' = Join-Path $src 'arasaka-inject.exe'
    'arasaka-inject32.exe' = Join-Path $i686 'arasaka-inject.exe'
    'arasaka-winmod64.dll' = Join-Path $src 'arasaka_winmod.dll'
    'arasaka-winmod32.dll' = Join-Path $i686 'arasaka_winmod.dll'
}
$pins = Join-Path $keys 'arasaka-winmod.pin'
$links = @{ 'Task manager' = Join-Path $tm 'rtaskmgr-win32.exe'; 'WinRust Settings' = Join-Path $st 'rust-settings.exe' }

# `cargo test` puts exes built for the tests over the release ones: their settings live in a temp folder (`SANDBOX` in
# common\src\lib.rs) that goes when they close
function Need-Release($files) {
    foreach ($f in $files) {
        if (-not (Test-Path $f)) { throw "missing $f" }
        if ([Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($f)).Contains('winrust-test-')) { throw "$f was built for the tests: run cargo build --release again" }
    }
}

function Our-Debugger { "$((Get-ItemProperty $ifeo -ErrorAction SilentlyContinue).Debugger)" -match 'rtaskmgr' }
# $under: only the copies run from that folder
function Stop-Exe($names, [string]$under) {
    Get-Process $names -ErrorAction SilentlyContinue | Where-Object { -not $under -or $_.Path -like "$under\*" } | Stop-Process -Force -PassThru | Wait-Process -Timeout 20 -ErrorAction SilentlyContinue
}
# $pairs: destination = source. An exe still held (an open file window, a process being torn down) is moved aside to free its
# name; a failed copy puts every exe moved aside back, so a half-updated set never mixes versions or misses an exe
function Swap-Files($pairs) {
    foreach ($d in $pairs.Keys | Split-Path | Sort-Object -Unique) {
        New-Item -ItemType Directory $d -Force | Out-Null
        Get-ChildItem $d -Filter *.old -ErrorAction SilentlyContinue | Remove-Item -ErrorAction SilentlyContinue
    }
    $moved = [ordered]@{}
    try {
        foreach ($to in $pairs.Keys) {
            if (Test-Path $to) { $moved[$to] = "$to.$([guid]::NewGuid().ToString('N')).old"; Move-Item $to $moved[$to] -Force }
            Copy-Item $pairs[$to] $to
        }
    } catch {
        foreach ($to in $moved.Keys) {
            Remove-Item $to -Force -ErrorAction SilentlyContinue
            Move-Item $moved[$to] $to -Force -ErrorAction Continue
        }
        throw
    }
}
function Register-Elevated([string]$name, [hashtable]$action, [hashtable]$settings) {
    Register-ScheduledTask -TaskName $name -Force -Action (New-ScheduledTaskAction @action) `
        -Principal (New-ScheduledTaskPrincipal -UserId "$env:USERDOMAIN\$env:USERNAME" -LogonType Interactive -RunLevel Highest) `
        -Settings (New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) @settings) | Out-Null
}
function Install-Apps {
    $pairs = [ordered]@{}
    foreach ($d in $appFiles.Keys) { foreach ($f in $appFiles[$d]) { $pairs[(Join-Path $d $f)] = Join-Path $src $f } }
    Need-Release $pairs.Values
    Stop-Exe 'rtaskmgr-win32', 'rust-settings'
    Stop-Exe arasaka-shell $keys
    if (Test-Path $rfSrc) { Stop-Exe rustyfiles $keys; $pairs[$rf] = $rfSrc }
    foreach ($f in $winfx.Keys) { if (-not (Test-Path $winfx[$f])) { throw "missing $($winfx[$f])" }; $pairs[(Join-Path $keys $f)] = $winfx[$f] }
    Stop-Exe 'arasaka-inject', 'arasaka-inject32' $keys
    Swap-Files $pairs
    # a module already loaded in a program keeps its own image: the pins are those of the files just copied
    $winfx.Keys | ForEach-Object { "$_ $((Get-FileHash (Join-Path $keys $_) -Algorithm SHA256).Hash.ToLower())" } | Set-Content $pins -Encoding ascii
    # owned by the administrators, as the loaders check; packaged apps (AppContainer, restricted ones too) may load the module
    icacls $keys /setowner '*S-1-5-32-544' /T /C /Q | Out-Null
    icacls $keys /grant '*S-1-15-2-1:(OI)(CI)(RX)' '*S-1-15-2-2:(OI)(CI)(RX)' /C /Q | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "icacls failed on $keys" }
    # the search and the Start panel list Start Menu shortcuts only
    $sh = New-Object -ComObject WScript.Shell
    foreach ($n in $links.Keys) { $l = $sh.CreateShortcut((Join-Path $menu "$n.lnk")); $l.TargetPath = $links[$n]; $l.Save() }
    # rtaskmgr relaunches itself through this task to end protected processes without a UAC prompt
    Register-Elevated rtaskmgr @{ Execute = $links['Task manager'] } @{ MultipleInstances = 'Parallel' }
    # the shell runs it while the user's setting is on: Windows hides the keys going to an elevated app (a game run as
    # admin) from the shell
    $helper = Join-Path $keys 'arasaka-shell.exe'
    Register-Elevated arasaka-keys @{ Execute = $helper; Argument = '--keys' } @{ MultipleInstances = 'IgnoreNew'; Priority = 4 }
    # the shell runs it for the processor's temperature, which only an elevated program may read
    Register-Elevated arasaka-temp @{ Execute = $helper; Argument = '--temp' } @{ MultipleInstances = 'IgnoreNew' }
    # the shell runs it while the window module is on, and ends it when it turns off or the shell stops
    Register-Elevated arasaka-winfx @{ Execute = (Join-Path $keys 'arasaka-inject.exe'); Argument = '--watch' } @{ MultipleInstances = 'IgnoreNew' }
    # the shell was started before the task existed: it could not run it
    if (Get-Process arasaka-shell -ErrorAction SilentlyContinue) { Start-ScheduledTask arasaka-winfx }
    $old = (Get-ItemProperty $ifeo -ErrorAction SilentlyContinue).Debugger
    if ($old -and -not (Our-Debugger) -and -not (Test-Path $ifeoSaved)) { New-Item $ifeoSaved -Force | Out-Null; Set-ItemProperty $ifeoSaved Debugger $old }
    # New-Item -Force on a key that exists makes it again without its values
    if (-not (Test-Path $ifeo)) { New-Item $ifeo | Out-Null }
    Set-ItemProperty $ifeo Debugger "`"$($links['Task manager'])`""
}
function Remove-Apps {
    # the elevated tasks go first: a failed step below must not leave them registered
    Unregister-ScheduledTask arasaka-keys, arasaka-temp, arasaka-winfx -Confirm:$false -ErrorAction SilentlyContinue
    # its folder goes below: the file windows opened from it close
    Stop-Exe 'arasaka-shell', 'rust-explorer', 'rustyfiles', 'arasaka-inject', 'arasaka-inject32' $keys
    # a module still loaded in an open program cannot be deleted, only moved: to Windows' temp folder, cleaned with it
    foreach ($f in $winfx.Keys | Where-Object { $_ -like '*.dll' }) {
        $p = Join-Path $keys $f
        if (Test-Path $p) {
            try { Remove-Item $p -Force } catch { Move-Item $p (Join-Path $env:SystemRoot "Temp\$f.$([guid]::NewGuid().ToString('N')).old") -Force }
        }
    }
    $exe = $links['Task manager']
    if (Test-Path $exe) {
        Stop-Exe rtaskmgr-win32
        # what its Speed page switched on (profile, shell blocks, debloat groups) needs the exe to be undone
        $p = Start-Process $exe -ArgumentList '--undo-speed' -Wait -PassThru -WindowStyle Hidden
        if ($p.ExitCode -ne 0) { throw "rtaskmgr --undo-speed failed: exit code $($p.ExitCode)" }
    }
    # the registry before the exe: with the exe gone and our Debugger left, taskmgr.exe would not start at all
    $prior = (Get-ItemProperty $ifeoSaved -ErrorAction SilentlyContinue).Debugger
    if ($prior) { Set-ItemProperty $ifeo Debugger $prior } elseif (Our-Debugger) { Remove-ItemProperty $ifeo Debugger }
    Remove-Item $ifeoSaved -ErrorAction SilentlyContinue
    Unregister-ScheduledTask rtaskmgr -Confirm:$false -ErrorAction SilentlyContinue
    Stop-Exe 'rtaskmgr-win32', 'rust-settings'
    $links.Keys | ForEach-Object { Remove-Item (Join-Path $menu "$_.lnk") -ErrorAction SilentlyContinue }
    $appFiles.Keys | Where-Object { Test-Path $_ } | ForEach-Object { Remove-Item $_ -Recurse -Force }
}

# The admin's steps, in an elevated copy of this script: AutoRestartShell (its original value kept in our switch key),
# the shell policy and the Program Files apps.
if ($Machine) {
    # another account's password at the prompt: the policy, the tasks and the folders would be that account's
    if ($User -ne $me) { exit 5 }
    $shell = Join-Path $dir 'rs-shell.exe'
    if ($Remove) {
        if ($Saved -ne '') { Set-ItemProperty $winlogon AutoRestartShell ([int]$Saved) -Type DWord }
        if ((Get-ItemProperty $policy -ErrorAction SilentlyContinue).Shell -eq $shell) { Remove-ItemProperty $policy Shell }
        Remove-Apps
    } else {
        if (-not $Apps) {
            Set-ItemProperty $winlogon AutoRestartShell 0 -Type DWord
            if (-not (Test-Path $policy)) { New-Item $policy | Out-Null }
            Set-ItemProperty $policy Shell $shell
        }
        Install-Apps
    }
    exit
}
function Machine([string]$extra) {
    $p = Start-Process powershell -Verb RunAs -Wait -PassThru -WindowStyle Hidden -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`" -Machine -User $me $extra"
    if ($p.ExitCode -eq 5) { throw 'elevated step refused: it must run as the user ArasakaOS is for, who must be an administrator' }
    if ($p.ExitCode -ne 0) { throw "elevated step failed: exit code $($p.ExitCode)" }
}
# open file windows are left alone, a copy in progress among them: their exe is moved aside below, new windows take the new one
# topbar is closed first: only a closed topbar gives back the screen strip it reserved, a killed one leaves it to the windows
function Stop-Ours {
    Add-Type -Namespace ArasakaOS -Name Win -MemberDefinition @'
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern System.IntPtr FindWindow(string c, string n);
[DllImport("user32.dll")] public static extern bool PostMessage(System.IntPtr h, uint m, System.IntPtr w, System.IntPtr l);
'@
    $ours = Get-Process topbar -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$dir\*" }
    $bar = [ArasakaOS.Win]::FindWindow('topbar', $null)
    if ($ours -and $bar -ne [IntPtr]::Zero -and [ArasakaOS.Win]::PostMessage($bar, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)) {
        $ours | Wait-Process -Timeout 5 -ErrorAction SilentlyContinue
    }
    Stop-Exe ($exes | Where-Object { $_ -ne 'rust-explorer.exe' } | ForEach-Object { $_ -replace '\.exe$' }) $dir
}

# ShellAppRuntime stands in for Explorer: left running, it keeps the shell window and Explorer shows no desktop
function Start-Explorer {
    if (Get-Process explorer -ErrorAction SilentlyContinue) { return }
    Get-Process ShellAppRuntime -ErrorAction SilentlyContinue | Stop-Process -Force -PassThru | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue
    Start-Process explorer.exe
}

if ($Remove) {
    Unregister-ScheduledTask rs-overlay -Confirm:$false -ErrorAction SilentlyContinue
    $restart = (Get-ItemProperty $switch -ErrorAction SilentlyContinue).AutoRestartShell
    # the folder binding first: it points to the rust-explorer the elevated step removes
    $verbs | Where-Object { Our-Verb $_ } | ForEach-Object { Remove-Item (Split-Path $_) -Recurse }
    Machine $(if ($null -ne $restart) { "-Remove -Saved $restart" } else { '-Remove' })
    Remove-RustyFilesKeys
    Remove-Item $switch -Recurse -ErrorAction SilentlyContinue
    Stop-Ours
    # left behind, it would make WinRust's own reshell take this machine for ArasakaOS
    Remove-Item (Join-Path $dir 'arasaka-shell.exe') -Force -ErrorAction SilentlyContinue
    Start-Explorer
    "removed: Explorer is the shell again"
    exit
}

if ($Apps) { Machine '-Apps'; $null = Ready-RustyFiles; "task manager and settings app installed in $programFiles"; exit }

# checked before anything stops: a missing build would leave the session with no shell at all
Need-Release ($exes | ForEach-Object { Join-Path $src $_ })
New-Item -ItemType Directory $dir -Force | Out-Null
Stop-Ours
try {
    $pairs = [ordered]@{}
    foreach ($e in $exes) { $pairs[(Join-Path $dir $e)] = Join-Path $src $e }
    Swap-Files $pairs
    # an rs-shell WinRust's launcher left here takes the session over from ours when it is the newer of the two
    $left = Join-Path $env:LOCALAPPDATA 'plugin-launcher\bin\rs-shell.exe'
    if (Test-Path $left) { Move-Item $left "$left.old" -Force -ErrorAction Continue }
    # an open file window holds the fonts: only a changed one is copied (a rebuilt copy with the same bytes is not), and
    # one still held stays as it was until the next install
    $fonts = Join-Path $dir 'fonts'
    New-Item -ItemType Directory $fonts -Force | Out-Null
    foreach ($font in Get-ChildItem (Join-Path $PSScriptRoot 'fonts') -File) {
        $to = Get-Item (Join-Path $fonts $font.Name) -ErrorAction SilentlyContinue
        $same = $to -and $to.Length -eq $font.Length -and ($to.LastWriteTimeUtc -eq $font.LastWriteTimeUtc -or
            (Get-FileHash $to.FullName -ErrorAction SilentlyContinue).Hash -eq (Get-FileHash $font.FullName).Hash)
        if ($same) { continue }
        try { Copy-Item $font.FullName -Destination $fonts -ErrorAction Stop }
        catch { Write-Warning "$($font.Name) is in use: the installed copy stays until the next install" }
    }
} finally {
    # the shell was stopped above: whatever happened, the session gets one again, Explorer when ours is missing
    if (-not (Test-Path (Join-Path $dir 'rs-shell.exe'))) {
        Start-Explorer
    } else {
        # within a session, beside whatever runs: the shell mode would start the autostart programs a second time
        Start-Process (Join-Path $dir 'rs-shell.exe') '--overlay'
    }
}
if ($Deploy) {
    "deployed to $dir"
    $stale = $appFiles.Keys | ForEach-Object { $d = $_; $appFiles[$d] | Where-Object { (Test-Path (Join-Path $d $_)) -and
        (Get-FileHash (Join-Path $d $_)).Hash -ne (Get-FileHash (Join-Path $src $_)).Hash } }
    if ((Test-Path $rf) -and (Test-Path $rfSrc) -and (Get-FileHash $rf).Hash -ne (Get-FileHash $rfSrc).Hash) { $stale = @($stale) + 'rustyfiles.exe' }
    if ($stale) { Write-Warning "older in Program Files, run install.ps1 -Apps: $($stale -join ', ')" }
    exit
}

# the previous theme (C# + web pages), retired
Unregister-ScheduledTask ArasakaShell -Confirm:$false -ErrorAction SilentlyContinue
Get-Process ArasakaShell -ErrorAction SilentlyContinue | Stop-Process -Force

if (-not (Test-Path $switch)) { New-Item $switch | Out-Null }
$saved = (Get-ItemProperty $switch).AutoRestartShell
$current = (Get-ItemProperty $winlogon).AutoRestartShell
# absent means Windows' default, which restarts the shell; a saved 0 beside Winlogon's 0 is our own 0, not the user's
if ($null -eq $saved -or ($saved -eq 0 -and $current -eq 0)) {
    Set-ItemProperty $switch AutoRestartShell $(if ($null -eq $saved -and $null -ne $current) { [int]$current } else { 1 }) -Type DWord
}
Machine ''
Set-ItemProperty $switch ReplaceExplorer 1 -Type DWord
$files = Files-Exe (Ready-RustyFiles)

# the logon task of earlier installs, which started the shell beside Explorer
Unregister-ScheduledTask rs-overlay -Confirm:$false -ErrorAction SilentlyContinue
foreach ($k in $verbs) {
    if ((Test-Path $k) -and -not (Our-Verb $k)) { Write-Warning "another program opens folders, left as it is: $k"; continue }
    New-Item $k -Force | Out-Null
    Set-ItemProperty $k '(default)' "`"$files`" `"%1`""
    Set-ItemProperty $k DelegateExecute ''
}
"installed in ${dir}: ArasakaOS replaces Explorer from the next sign-in"
