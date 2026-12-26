# Sensr Windows Installer
# Usage: irm https://raw.githubusercontent.com/Hryzleff/sensr/main/setup.ps1 | iex

& {
    $ErrorActionPreference = "Stop"
    $ProgressPreference = "SilentlyContinue"

    try {
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    } catch {
        # Already using a modern TLS stack
    }

    $repo = "Hryzleff/sensr"
    $apiUrl = "https://api.github.com/repos/$repo/releases/latest"
    $headers = @{
        "User-Agent" = "Sensr-Setup/1.2"
        "Accept"     = "application/vnd.github+json"
    }

    $installDir = Join-Path $env:LOCALAPPDATA "Sensr"
    $exePath = Join-Path $installDir "sensr.exe"
    $tmpExe = Join-Path $env:TEMP ("sensr-install-" + [guid]::NewGuid().ToString("N") + ".exe")
    $tmpSums = Join-Path $env:TEMP ("sensr-sums-" + [guid]::NewGuid().ToString("N") + ".txt")

    Write-Host ""
    Write-Host "Sensr Installer" -ForegroundColor Cyan
    Write-Host "---------------" -ForegroundColor DarkGray

    try {
        Write-Host "[1/5] Fetching latest release metadata..." -ForegroundColor Gray
        $release = Invoke-RestMethod -Uri $apiUrl -Headers $headers -UseBasicParsing -TimeoutSec 30
        $tag = $release.tag_name
        if (-not $tag) {
            throw "Could not determine latest release tag from $apiUrl."
        }

        $exeAsset = $release.assets | Where-Object { $_.name -eq "sensr.exe" } | Select-Object -First 1
        $sumsAsset = $release.assets | Where-Object { $_.name -eq "SHA256SUMS.txt" } | Select-Object -First 1

        if (-not $exeAsset) {
            throw "Release $tag does not contain a sensr.exe asset."
        }
        if (-not $sumsAsset) {
            throw "Release $tag does not contain SHA256SUMS.txt. Refusing unverified install."
        }

        Write-Host "[2/5] Downloading Sensr $tag and SHA256SUMS.txt..." -ForegroundColor Gray
        Invoke-WebRequest -Uri $exeAsset.browser_download_url -OutFile $tmpExe -Headers $headers -UseBasicParsing -TimeoutSec 120
        Invoke-WebRequest -Uri $sumsAsset.browser_download_url -OutFile $tmpSums -Headers $headers -UseBasicParsing -TimeoutSec 30

        Write-Host "[3/5] Verifying SHA-256 checksum..." -ForegroundColor Gray
        $expectedHash = $null
        $sumLines = Get-Content -Path $tmpSums -Encoding UTF8
        foreach ($rawLine in $sumLines) {
            $line = $rawLine.TrimStart([char]0xFEFF).Trim()
            if ($line -match '^([0-9a-fA-F]{64})\s+\*?sensr\.exe$') {
                $expectedHash = $Matches[1].ToLowerInvariant()
                break
            }
        }
        if (-not $expectedHash) {
            throw "No SHA-256 entry for sensr.exe found in SHA256SUMS.txt."
        }

        $actualHash = (Get-FileHash -Path $tmpExe -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($actualHash -ne $expectedHash) {
            throw "SHA-256 checksum mismatch! Expected $expectedHash, got $actualHash. Installation aborted."
        }
        Write-Host "      Verified: $actualHash" -ForegroundColor Green

        Write-Host "[4/5] Installing to $exePath..." -ForegroundColor Gray
        $running = Get-Process -Name "sensr" -ErrorAction SilentlyContinue
        if ($running) {
            Write-Host "      Stopping running Sensr instance..." -ForegroundColor DarkGray
            $running | Stop-Process -Force -ErrorAction SilentlyContinue
            for ($i = 0; $i -lt 25; $i++) {
                if (-not (Get-Process -Name "sensr" -ErrorAction SilentlyContinue)) { break }
                Start-Sleep -Milliseconds 200
            }
        }

        $stillRunning = Get-Process -Name "sensr" -ErrorAction SilentlyContinue
        if (-not (Test-Path -LiteralPath $installDir)) {
            New-Item -ItemType Directory -Path $installDir -Force | Out-Null
        }
        try {
            Copy-Item -LiteralPath $tmpExe -Destination $exePath -Force -ErrorAction Stop
        } catch {
            if ($stillRunning) {
                throw "Existing Sensr process is running as Administrator and locks $exePath. Right-click Sensr in the system tray -> Quit, then re-run this installer (or run PowerShell as Administrator)."
            }
            throw
        }

        # Create Start Menu shortcut
        $startMenuDir = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
        if (Test-Path -LiteralPath $startMenuDir) {
            $shortcutPath = Join-Path $startMenuDir "Sensr.lnk"
            $wsh = New-Object -ComObject WScript.Shell
            $shortcut = $wsh.CreateShortcut($shortcutPath)
            $shortcut.TargetPath = $exePath
            $shortcut.WorkingDirectory = $installDir
            $shortcut.Description = "Sensr - Hardware Monitor & Stream Deck"
            $shortcut.IconLocation = "$exePath,0"
            $shortcut.Save()
        }

        # Add Windows Firewall inbound rule for TCP 3845 when running elevated
        $principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
        $isAdmin = $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
        if ($isAdmin) {
            try {
                $ruleName = "Sensr (TCP 3845)"
                $existingRule = Get-NetFirewallRule -DisplayName $ruleName -ErrorAction SilentlyContinue
                if ($existingRule) {
                    $existingRule | Remove-NetFirewallRule -ErrorAction SilentlyContinue
                }
                New-NetFirewallRule `
                    -DisplayName $ruleName `
                    -Direction Inbound `
                    -Protocol TCP `
                    -LocalPort 3845 `
                    -Action Allow `
                    -Profile Private, Domain `
                    -Program $exePath `
                    -ErrorAction Stop | Out-Null
                Write-Host "      Windows Firewall rule added for TCP 3845 (Private/Domain)." -ForegroundColor Green
            } catch {
                Write-Host "      Note: Could not add Windows Firewall rule ($($_.Exception.Message))." -ForegroundColor Yellow
            }
        } else {
            Write-Host "      Skipping Windows Firewall rule (not elevated). To open on tablets/phones, allow TCP 3845 or re-run as Admin." -ForegroundColor Yellow
        }

        if ($stillRunning) {
            Write-Host "[5/5] Action required to switch to Sensr $tag" -ForegroundColor Yellow
            Write-Host ""
            Write-Host "Sensr $tag was installed to $exePath, but an older elevated Sensr instance is still running on port 3845." -ForegroundColor Yellow
            Write-Host "  -> Right-click the Sensr icon in the system tray -> Quit, then launch Sensr from the Start Menu." -ForegroundColor White
            Write-Host ""
        } else {
            Write-Host "[5/5] Launching Sensr $tag..." -ForegroundColor Gray
            Start-Process -FilePath $exePath -WorkingDirectory $installDir

            $lanIp = $null
            try {
                $lanIp = Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue |
                    Where-Object {
                        $_.IPAddress -notlike "127.*" -and
                        $_.IPAddress -notlike "169.254.*" -and
                        $_.PrefixOrigin -ne "WellKnown"
                    } |
                    Sort-Object -Property InterfaceMetric |
                    Select-Object -First 1 -ExpandProperty IPAddress
            } catch {
                $lanIp = $null
            }

            Write-Host ""
            Write-Host "Sensr $tag installed and running!" -ForegroundColor Green
            Write-Host "  Local UI:   http://127.0.0.1:3845" -ForegroundColor White
            if ($lanIp) {
                Write-Host "  Phone/iPad: http://${lanIp}:3845 (or scan QR code in Sensr)" -ForegroundColor White
            } else {
                Write-Host "  Phone/iPad: http://<your-pc-ip>:3845 (or scan QR code in Sensr)" -ForegroundColor White
            }
            Write-Host "  Location:   $exePath" -ForegroundColor DarkGray
            Write-Host ""
        }
    } finally {
        if (Test-Path -LiteralPath $tmpExe) {
            Remove-Item -LiteralPath $tmpExe -Force -ErrorAction SilentlyContinue
        }
        if (Test-Path -LiteralPath $tmpSums) {
            Remove-Item -LiteralPath $tmpSums -Force -ErrorAction SilentlyContinue
        }
    }
}
