# Install or update Pawket's command-line program from its latest GitHub
# release, on Windows. Quit Pawket first.
#
#   irm https://raw.githubusercontent.com/repo-ing/pawket/main/install.ps1 | iex
#
# Settings (all optional), as environment variables: PAWKET_REPO
# (owner/name), PAWKET_INSTALL_DIR, and PAWKET_ZIP to install a trusted ZIP
# you already have. For the app with a Start menu entry, use Pawket-Setup.exe.

& {
    $ErrorActionPreference = 'Stop'
    Set-StrictMode -Version 2.0
    $ProgressPreference = 'SilentlyContinue'  # Invoke-WebRequest is far faster without it.

    function Fail([string]$Message) { throw "Pawket install: $Message" }

    $repo = if ($env:PAWKET_REPO) { $env:PAWKET_REPO } else { 'repo-ing/pawket' }
    $installDir = if ($env:PAWKET_INSTALL_DIR) { $env:PAWKET_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\pawket-cli' }
    # Relative to PowerShell's current folder, as typed.
    $installDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($installDir).TrimEnd('\')
    $marker = 'pawket-installer-v1'
    $zipName = 'pawket-windows-x64.zip'

    $arch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
    # Windows on Arm runs the x64 build through its emulation.
    if ($arch -notin @('AMD64', 'ARM64')) { Fail "there's no ready-made build for $arch Windows yet." }

    # Replace only a folder this installer made.
    if (Test-Path -LiteralPath $installDir) {
        $markerFile = Join-Path $installDir '.pawket-install'
        $ours = (Test-Path -LiteralPath $markerFile -PathType Leaf) -and
            ((Get-Content -LiteralPath $markerFile -TotalCount 1) -eq $marker)
        if (-not $ours) { Fail "$installDir exists and isn't a Pawket install. Set PAWKET_INSTALL_DIR to another folder." }
    }

    $parent = Split-Path -Parent $installDir
    New-Item -ItemType Directory -Force -Path $parent | Out-Null
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ("pawket-install-" + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $tmp | Out-Null
    $stage = Join-Path $parent ('.pawket-install-' + [Guid]::NewGuid().ToString('N'))
    $previous = "$stage-previous"
    try {
        $zip = Join-Path $tmp $zipName
        if ($env:PAWKET_ZIP) {
            Copy-Item -LiteralPath $env:PAWKET_ZIP -Destination $zip
        } else {
            [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
            $base = "https://github.com/$repo/releases/latest/download"
            Write-Host "Downloading $zipName..."
            Invoke-WebRequest -UseBasicParsing -Uri "$base/$zipName" -OutFile $zip
            $sums = (Invoke-WebRequest -UseBasicParsing -Uri "$base/SHA256SUMS").Content
            if ($sums -is [byte[]]) { $sums = [Text.Encoding]::UTF8.GetString($sums) }
            $expected = $null
            foreach ($line in ($sums -split "`n")) {
                $fields = $line.Trim() -split '\s+'
                if ($fields.Count -eq 2 -and $fields[1].TrimStart('*') -eq $zipName) { $expected = $fields[0].ToLowerInvariant() }
            }
            $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash.ToLowerInvariant()
            if (-not $expected -or $expected -ne $actual) { Fail "the download didn't match its checksum, so nothing was installed." }
        }

        Expand-Archive -LiteralPath $zip -DestinationPath (Join-Path $tmp 'unpacked')
        $package = Join-Path $tmp 'unpacked\Pawket'
        $exe = Join-Path $package 'pawket.exe'
        if (-not (Test-Path -LiteralPath $exe -PathType Leaf) -or -not (Test-Path -LiteralPath (Join-Path $package 'START.md'))) {
            Fail "the ZIP doesn't contain a complete Pawket program."
        }
        $version = & $exe --version
        if ($LASTEXITCODE -ne 0 -or "$version" -notlike 'pawket *') { Fail "the downloaded program couldn't start; nothing was changed." }

        # Stage beside the destination, keeping files Pawket saved there.
        if (Test-Path -LiteralPath $installDir) {
            Copy-Item -LiteralPath $installDir -Destination $stage -Recurse
        } else {
            New-Item -ItemType Directory -Path $stage | Out-Null
        }
        Copy-Item -Path (Join-Path $package '*') -Destination $stage -Recurse -Force
        Set-Content -LiteralPath (Join-Path $stage '.pawket-install') -Value $marker -Encoding ASCII

        if (Test-Path -LiteralPath $installDir) {
            try { Move-Item -LiteralPath $installDir -Destination $previous }
            catch { Fail "couldn't replace $installDir. Quit Pawket and run the installer again." }
        }
        try { Move-Item -LiteralPath $stage -Destination $installDir }
        catch {
            if (Test-Path -LiteralPath $previous) { Move-Item -LiteralPath $previous -Destination $installDir }
            Fail "couldn't install the new release; your previous install is unchanged."
        }
        if (Test-Path -LiteralPath $previous) { Remove-Item -LiteralPath $previous -Recurse -Force -ErrorAction SilentlyContinue }
    } finally {
        Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
        if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue }
    }

    # Put the folder on this user's PATH, once.
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    $entries = @(if ($userPath) { $userPath -split ';' | Where-Object { $_ } })
    if ($entries -notcontains $installDir) {
        [Environment]::SetEnvironmentVariable('Path', (@($entries) + $installDir) -join ';', 'User')
        $env:Path = "$env:Path;$installDir"
        Write-Host "Added $installDir to your PATH. Open a new terminal to use it everywhere."
    }

    Write-Host ""
    Write-Host "Pawket is installed: $(Join-Path $installDir 'pawket.exe') ($version)"
    Write-Host "Start it:   pawket serve --open"
    Write-Host "Save a link as MP3:   pawket get URL --format mp3"
    Write-Host ""
    Write-Host "For HLS links, SoundCloud, MP3, WAV and FLAC, also install FFmpeg. For YouTube,"
    Write-Host "TikTok and playlists, add yt-dlp. Pawket finds them on its own:"
    Write-Host "  winget install Gyan.FFmpeg yt-dlp.yt-dlp DenoLand.Deno"
    Write-Host ""
    Write-Host "To update, quit Pawket and run this installer again."
}
