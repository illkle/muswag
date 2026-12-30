# Exercise the exact command issued by the native updater on a hosted CI runner.
$ErrorActionPreference = 'Stop'
$guid = '84bd3c61-dde2-5bdf-8b98-c9cce0aedb66'
$app = "HKCU:\Software\$guid"
$uninstall = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$guid"
if ($env:GITHUB_ACTIONS -ne 'true' -or (Test-Path $app) -or (Test-Path $uninstall)) {
    throw 'Expected a clean CI profile'
}
$dir = Join-Path $env:RUNNER_TEMP 'Previous muswag installation'
$exe = Join-Path $dir 'muswag.exe'
$version = $env:MUSWAG_NIGHTLY_VERSION
$setup = "target\packaging\dist\muswag-Setup-$version.exe"
New-Item -ItemType Directory -Path $dir | Out-Null
Set-Content -Path $exe -Value 'previous executable'
New-Item -Path $app | Out-Null
New-ItemProperty -Path $app -Name InstallLocation -Value $dir | Out-Null
New-Item -Path $uninstall -Force | Out-Null
$process = Start-Process -FilePath $setup -ArgumentList '--updated', '/S' -Wait -PassThru
if ($process.ExitCode -ne 0 -or (Get-FileHash $exe).Hash -ne (Get-FileHash 'target\debug\muswag.exe').Hash) {
    throw 'Silent update failed to replace the previous executable'
}
# Check the executable itself. A shortcut with a separate .ico can hide a missing resource.
Add-Type -Name AppIcons -Namespace Muswag -MemberDefinition @'
    [System.Runtime.InteropServices.DllImport("shell32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
    public static extern uint ExtractIconEx(string path, int index, IntPtr large, IntPtr small, uint count);
'@
$icons = [Muswag.AppIcons]::ExtractIconEx($exe, -1, [IntPtr]::Zero, [IntPtr]::Zero, 0)
if ($icons -eq 0 -or $icons -eq [uint32]::MaxValue) {
    throw 'Windows could not find an icon in the installed muswag.exe'
}
if ((Get-ItemProperty $uninstall).DisplayVersion -ne $version) {
    throw 'Wrong uninstall entry'
}
$remover = Join-Path $dir 'Uninstall muswag.exe'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'muswag.lnk'
# Simulate a running player without opening a window or touching a real profile.
$busy = [System.IO.File]::Open($exe, 'Open', 'Read', 'Read')
try {
    $process = Start-Process -FilePath $remover -ArgumentList '/S' -WindowStyle Hidden -Wait -PassThru
    if ($process.ExitCode -eq 0) { throw 'Silent uninstall reported success for a busy player' }
    foreach ($item in @($app, $uninstall, $exe, $remover, $shortcut, "$dir\muswag.ico")) {
        if (-not (Test-Path -LiteralPath $item)) { throw "Busy uninstall removed $item" }
    }
} finally {
    $busy.Dispose()
}
$process = Start-Process -FilePath $remover -ArgumentList '/S' -WindowStyle Hidden -Wait -PassThru
if ($process.ExitCode -ne 0 -or (Test-Path $exe) -or (Test-Path $app) -or (Test-Path $uninstall) -or
    (Test-Path $remover) -or (Test-Path $shortcut) -or (Test-Path "$dir\muswag-cleanup.exe")) {
    throw 'Silent uninstall failed'
}
