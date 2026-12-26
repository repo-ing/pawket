param([Parameter(Mandatory=$true)][string]$Installer)
$ErrorActionPreference = 'Stop'
$setup = Start-Process -FilePath (Resolve-Path $Installer) -ArgumentList '/S' -Wait -PassThru
if ($setup.ExitCode -ne 0) { throw "Installer exited with $($setup.ExitCode)" }
$dir = Join-Path $env:LOCALAPPDATA 'Programs\Pawket'
$link = Join-Path ([Environment]::GetFolderPath('Programs')) 'Pawket.lnk'
$shell = New-Object -ComObject WScript.Shell
if ($shell.CreateShortcut($link).TargetPath -ne "$dir\Start Pawket.cmd") { throw 'Missing Pawket Start menu shortcut' }
$oldPath = $env:PATH
try {
    $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
    foreach ($tool in 'deno','yt-dlp','ffmpeg') {
        $flag = if ($tool -eq 'ffmpeg') { '-version' } else { '--version' }
        & "$dir\media-tools\$tool.exe" $flag | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "$tool failed its version check" }
    }
    Start-Process -FilePath $link
    $base = 'http://127.0.0.1:3987'
    for ($i=0; $i -lt 60; $i++) {
        try { if ((Invoke-RestMethod "$base/health").status -eq 'ok') { break } } catch { }
        Start-Sleep 1
    }
    $page = (Invoke-WebRequest "$base/").Content
    $token = [regex]::Match($page, 'name="pawket-token" content="([^"]+)"').Groups[1].Value
    if (!$token) { throw 'Start menu launch did not open the Pawket service' }
    $headers = @{'X-Pawket-Token'=$token}
    $url = 'https://www.w3schools.com/html/mov_bbb.mp4'
    $info = Invoke-RestMethod "$base/v1/inspect" -Method Post -Headers $headers -ContentType 'application/json' -Body (@{url=$url}|ConvertTo-Json)
    foreach ($extension in 'mp3','mp4') {
        $format = $info.formats | Where-Object extension -eq $extension | Select-Object -First 1
        if (!$format) { throw "Missing $extension offer" }
        $result = Invoke-RestMethod "$base/v1/download" -Method Post -Headers $headers -ContentType 'application/json' -Body (@{url=$url;format_id=$format.id}|ConvertTo-Json)
        $file = Join-Path $env:TEMP "pawket-smoke.$extension"
        Invoke-WebRequest ($base+$result.url) -OutFile $file
        & "$dir\media-tools\ffmpeg.exe" -v error -i $file -f null NUL
        if ($LASTEXITCODE -ne 0) { throw "Could not decode $extension download" }
        Write-Host "Verified $extension download"
    }

    # Always ready for a phone: opens with Windows, with no window.
    function Get-Mine { @(Get-Process pawket -ErrorAction SilentlyContinue | Where-Object Path -eq "$dir\pawket.exe") }
    function Wait-Until($what, $seen) {
        for ($i=0; $i -lt 40; $i++) { if (& $seen) { return }; Start-Sleep -Milliseconds 500 }
        throw "Still not so: $what"
    }
    function Get-Token { [regex]::Match((Invoke-WebRequest "$base/").Content, 'name="pawket-token" content="([^"]+)"').Groups[1].Value }
    $run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
    $always = Invoke-RestMethod "$base/v1/always" -Headers $headers
    if (!$always.can -or $always.on) { throw "Always ready has to be offered, and off: $($always | ConvertTo-Json)" }
    if ((Get-Item $run).GetValue('Pawket')) { throw 'Pawket starts with Windows before anyone asked' }
    $always = Invoke-RestMethod "$base/v1/always/on" -Method Post -Headers $headers -ContentType 'application/json' -Body '{}'
    $line = (Get-Item $run).GetValue('Pawket')
    if (!$always.on -or !$line) { throw 'Always ready did not turn on' }
    Write-Host 'Verified off at first, then on'
    Get-Mine | Stop-Process -Force
    Wait-Until 'Pawket stopped' { @(Get-Mine).Count -eq 0 }

    # What Windows does with that line when someone signs in.
    if ($line -notmatch '^"([^"]+)" (.+)$') { throw "Windows can't read this: $line" }
    Start-Process -FilePath $Matches[1] -ArgumentList $Matches[2]
    Wait-Until 'Pawket is ready with no window' { try { (Invoke-RestMethod "$base/health").status -eq 'ok' } catch { $false } }
    $quiet = @(Get-Mine)
    if ($quiet.Count -ne 1 -or $quiet[0].MainWindowHandle -ne 0) { throw 'Pawket has a window' }
    if (Get-Process pawket-quiet -ErrorAction SilentlyContinue) { throw 'The starter is still there' }
    $headers = @{'X-Pawket-Token'=(Get-Token)}
    if (!(Invoke-RestMethod "$base/v1/always" -Headers $headers).on) { throw 'Always ready was forgotten' }
    $offers = (Invoke-RestMethod "$base/v1/inspect" -Method Post -Headers $headers -ContentType 'application/json' -Body (@{url=$url}|ConvertTo-Json)).formats
    if (!($offers | Where-Object extension -eq 'mp3')) { throw 'Without its window Pawket lost its media tools' }
    Write-Host 'Verified starting with Windows, with no window'

    $phone = Invoke-RestMethod "$base/v1/phone/on" -Method Post -Headers $headers -ContentType 'application/json' -Body '{}'
    Wait-Until 'Windows is asked to stay awake' { (powercfg /requests | Out-String) -match 'pawket\.exe' }
    Write-Host 'Verified that the computer stays awake'
    Write-Host "Phone link: $($phone.lasting -replace '#.*')"

    # Clicking Pawket now shows the page of the one that is open.
    Start-Process -FilePath $link
    Start-Sleep 5
    $open = @(Get-Mine)
    if ($open.Count -ne 1 -or $open[0].Id -ne $quiet[0].Id) { throw 'A second Pawket stayed open' }
    Write-Host 'Verified opening it twice'

    # Installing again over an open Pawket works, and keeps the choice.
    $again = Start-Process -FilePath (Resolve-Path $Installer) -ArgumentList '/S' -Wait -PassThru
    if ($again.ExitCode -ne 0) { throw "Installing over an open Pawket exited with $($again.ExitCode)" }
    if (@(Get-Mine).Count -ne 0) { throw 'The old Pawket still runs after an update' }
    Write-Host 'Verified an update over an open Pawket'
    if ((Get-Item $run).GetValue('Pawket') -ne $line) { throw 'An update forgot Always ready' }
    Write-Host 'Verified Always ready'
} finally {
    $env:PATH = $oldPath
    Get-Process pawket -ErrorAction SilentlyContinue | Where-Object Path -eq "$dir\pawket.exe" | Stop-Process
    Start-Process "$dir\Uninstall.exe" -ArgumentList '/S' -Wait
    # The uninstaller goes on from a copy of itself.
    for ($i=0; $i -lt 40 -and (Test-Path "$dir\pawket.exe"); $i++) { Start-Sleep -Milliseconds 500 }
    if ((Get-Item 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run').GetValue('Pawket')) { throw 'Pawket still starts with Windows after it was removed' }
    if (Test-Path "$dir\pawket.exe") { throw 'Pawket is still there after it was removed' }
    Write-Host 'Verified uninstalling'
}
