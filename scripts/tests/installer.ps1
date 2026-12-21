# Installs, upgrades, starts and removes the built package. Only for a disposable
# build machine: it uses the real desktop, registry and settings folders.
param([Parameter(Mandatory)][string]$Setup, [Parameter(Mandatory)][string]$Package)
$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'Run this only on a build machine.' }
$Setup = (Resolve-Path $Setup).Path; $Package = (Resolve-Path $Package).Path
$dir = Join-Path $env:LOCALAPPDATA 'FANTAA Launcher'
$launcher = Join-Path $dir 'FANTAA Launcher.exe'; $engine = Join-Path $dir 'fantaa-engine.exe'
$desktop = [Environment]::GetFolderPath('Desktop')
$settings = Join-Path $env:APPDATA 'app.fantaa.launcher'; $shared = Join-Path $env:APPDATA 'app.skuza.vodka'
$shell = New-Object -ComObject WScript.Shell
Add-Type @'
using System; using System.Text; using System.Runtime.InteropServices;
public class Win { delegate bool D(IntPtr h, IntPtr l);
 [DllImport("user32")] static extern bool EnumWindows(D d, IntPtr l);
 [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
 [DllImport("user32", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
 [DllImport("user32")] static extern bool IsWindowVisible(IntPtr h);
 public static bool Has(uint pid) { bool r = false; EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); var b = new StringBuilder(200); GetClassName(h, b, 200); if (p == pid && b.ToString() == "Tauri Window" && IsWindowVisible(h)) r = true; return true; }, IntPtr.Zero); return r; } }
'@
function Assert($ok, $what) { if (-not $ok) { throw "FAILED: $what" }; Write-Host "ok: $what" }
function Install { $p = Start-Process $Setup '/S' -Wait -PassThru; $p.ExitCode }
function Target($name) { $shell.CreateShortcut((Join-Path $desktop $name)).TargetPath }
function Stop-Ours { Get-Process | Where-Object { $_.Path -and $_.Path.StartsWith($dir) } | Stop-Process -Force; Start-Sleep 2 }
# Starts the program a shortcut names and waits for a visible window.
function Open-Shortcut($name, $limit = 30) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    Start-Process (Join-Path $desktop $name)
    while ($watch.Elapsed.TotalSeconds -lt $limit) {
        foreach ($p in Get-Process | Where-Object { $_.Path -and (Split-Path $_.Path) -eq $dir }) {
            if ([Win]::Has($p.Id)) { return $watch.Elapsed.TotalSeconds }
        }
        Start-Sleep -Milliseconds 200
    }
    throw "FAILED: $name opened no window in $limit s"
}

# An installation under the old names, just updated, with a quick play shortcut
# and a large shader cache in the folder older versions used.
Expand-Archive $Package $dir
Set-Content (Join-Path $dir 'vodka-launcher.exe.old') 'old'
New-Item HKCU:\Software\FANTAA -Force | Set-ItemProperty -Name InstallDir -Value $dir
foreach ($s in @('FANTAA Launcher.lnk', ''), @('FANTAA.lnk', '--play')) {
    $link = $shell.CreateShortcut((Join-Path $desktop $s[0]))
    $link.TargetPath = Join-Path $dir 'vodka-launcher.exe'; $link.Arguments = $s[1]
    $link.WorkingDirectory = $dir; $link.IconLocation = "$dir\vodka-launcher.exe,0"; $link.Save()
}
$bytes = New-Object byte[] 2000
foreach ($i in 0..255) { New-Item -ItemType Directory -Force (Join-Path $shared ('cache\shaders\{0:x2}' -f $i)) | Out-Null }
foreach ($i in 0..29999) { [IO.File]::WriteAllBytes((Join-Path $shared ('cache\shaders\{0:x2}\{1:x62}' -f ($i % 256), $i)), $bytes) }
New-Item -ItemType Directory -Force "$shared\data" | Out-Null; Set-Content "$shared\data\save" 'progress'
@{ paths = @{ larpExe = "$dir\vodka.exe"; cacheDir = "$shared\cache"; dataDir = "$shared\data" }; language = 'pl' } |
    ConvertTo-Json | ForEach-Object { [IO.File]::WriteAllText("$shared\launcher-config.json", $_) }

# A running launcher must stop the installer before it changes anything.
$held = [IO.File]::Open("$dir\vodka-launcher.exe", 'Open', 'Read', 'Read')
try { Assert ((Install) -ne 0 -and -not (Test-Path $launcher)) 'refuses while the launcher is running' } finally { $held.Dispose() }

Assert ((Install) -eq 0) 'upgrade finished'
Assert ((Test-Path $launcher) -and (Test-Path $engine)) 'new names installed'
Assert (-not (Get-ChildItem $dir -Force -Filter '*vodka*')) 'no old names left'
Assert ((Target 'FANTAA Launcher.lnk') -eq $launcher) 'desktop shortcut opens the new launcher'
$time = Open-Shortcut 'FANTAA Launcher.lnk'
Assert ($time -lt 15) "window after $([math]::Round($time, 1)) s with 30000 shaders waiting"
Start-Sleep 6
Assert ((Target 'FANTAA.lnk') -eq $launcher) 'quick play shortcut follows'
Assert (Test-Path "$settings\data\save") 'saves copied'
Assert (Test-Path "$settings\bring-shaders.txt") 'shaders wait for the first preparation'
$core = (Get-Content -Raw "$settings\launcher-config.json" -ErrorAction SilentlyContinue | ConvertFrom-Json).paths.larpExe
Assert ($core -eq $engine) "settings name the new engine ($core)"
$again = Open-Shortcut 'FANTAA Launcher.lnk'
Assert ($again -lt 5) 'a second click keeps the window'
Stop-Ours
& $engine --version; Assert ($LASTEXITCODE -eq 0) 'engine starts under its new name'

# What an update leaves behind: the packaged names again.
Move-Item $engine "$dir\vodka.exe"; Copy-Item $launcher "$dir\vodka-launcher.exe"; Copy-Item $launcher "$launcher.old"
Open-Shortcut 'FANTAA Launcher.lnk' | Out-Null; Start-Sleep 5
Assert ((Test-Path $engine) -and -not (Get-ChildItem $dir -Force -Filter '*vodka*')) 'an update ends with the new names'
Assert (-not (Test-Path "$launcher.old")) 'the previous launcher is removed'
Stop-Ours
Start-Process "$dir\Uninstall.exe" '/S' -Wait; Start-Sleep 5
Assert (-not (Test-Path $launcher) -and -not (Test-Path $engine) -and -not (Test-Path "$desktop\FANTAA Launcher.lnk")) 'uninstalled'
Assert (Test-Path "$settings\data\save") 'saves kept'
