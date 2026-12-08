<#
.SYNOPSIS
  Creates RiSol.lnk: a shortcut that opens FlowDraft in RiSol mode with the RiSol colour icon.

.DESCRIPTION
  Target  = flowdraft.exe, arguments "--risol", icon = assets\risol\risol.ico.
  The shortcut is written INSIDE THE PROJECT FOLDER (the folder above app\) unless -OutDir says
  another folder. It refuses the Desktop and the Start menu: copy or pin the file yourself if
  you want it there.

  It does not need the engine: Run RiSol finds engine\bin\risol.cmd the same way plain FlowDraft does.

.PARAMETER OutDir
  Folder to write RiSol.lnk into. Default: the project folder.

.PARAMETER Exe
  The flowdraft.exe to start. Default: app\target\release\flowdraft.exe, else app\target\debug\flowdraft.exe.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File app\scripts\make-risol-shortcut.ps1
#>
param(
    [string]$OutDir,
    [string]$Exe
)

$ErrorActionPreference = 'Stop'
$appDir = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$projectDir = (Resolve-Path (Join-Path $appDir '..')).Path
if (-not $OutDir) { $OutDir = $projectDir }
$OutDir = [System.IO.Path]::GetFullPath($OutDir)

# Never write to the Desktop or the Start menu.
$forbidden = @(
    [Environment]::GetFolderPath('Desktop'),
    [Environment]::GetFolderPath('CommonDesktopDirectory'),
    [Environment]::GetFolderPath('StartMenu'),
    [Environment]::GetFolderPath('CommonStartMenu'),
    [Environment]::GetFolderPath('Programs'),
    [Environment]::GetFolderPath('CommonPrograms'),
    [Environment]::GetFolderPath('Startup')
) | Where-Object { $_ }
foreach ($f in $forbidden) {
    $f = [System.IO.Path]::GetFullPath($f).TrimEnd('\')
    if ($OutDir.TrimEnd('\').StartsWith($f, [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "Refusing to write into '$OutDir' (inside '$f'). Use the project folder or another folder."
    }
}
if (-not (Test-Path $OutDir -PathType Container)) { throw "Folder not found: $OutDir" }

if (-not $Exe) {
    foreach ($c in @('target\release\flowdraft.exe', 'target\debug\flowdraft.exe')) {
        $p = Join-Path $appDir $c
        if (Test-Path $p) { $Exe = $p; break }
    }
}
if (-not $Exe -or -not (Test-Path $Exe)) { throw "flowdraft.exe not found. Run 'cargo build' in app\ first, or pass -Exe." }
$Exe = (Resolve-Path $Exe).Path

$ico = Join-Path $appDir 'assets\risol\risol.ico'
if (-not (Test-Path $ico)) {
    & $Exe --make-risol-icons (Join-Path $appDir 'assets\risol') | Out-Null
}
if (-not (Test-Path $ico)) { throw "RiSol icon not found: $ico" }

$lnk = Join-Path $OutDir 'RiSol.lnk'
$shell = New-Object -ComObject WScript.Shell
$s = $shell.CreateShortcut($lnk)
$s.TargetPath = $Exe
$s.Arguments = '--risol'
$s.WorkingDirectory = $projectDir
$s.IconLocation = "$ico,0"
$s.Description = 'RiSol - process simulation front end (FlowDraft in RiSol mode)'
$s.WindowStyle = 1
$s.Save()
[void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($shell)

Write-Output "Created $lnk"
Write-Output "  target: $Exe --risol"
Write-Output "  icon:   $ico"
