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
if ((Get-ItemProperty $uninstall).DisplayVersion -ne $version) {
    throw 'Wrong uninstall entry'
}
$process = Start-Process -FilePath "$dir\Uninstall muswag.exe" -ArgumentList '/S' -Wait -PassThru
if ($process.ExitCode -ne 0 -or (Test-Path $exe) -or (Test-Path $app) -or (Test-Path $uninstall)) {
    throw 'Silent uninstall failed'
}
