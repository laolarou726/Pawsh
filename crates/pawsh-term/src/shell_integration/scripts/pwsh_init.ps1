# Pawsh automatic shell integration for PowerShell (pwsh / Windows PowerShell)
# Emits OSC 133 (A/B/C/D), URL-encoded OSC 7 CWD, and OSC 1337 SetUserVar.
if ($env:PAWSH_SHELL_INTEGRATION) {
    return
}
$env:PAWSH_SHELL_INTEGRATION = "1"
$global:__pawshOsc133Loaded = $true

function global:Set-PawshUserVar {
    param(
        [Parameter(Mandatory = $true)][string]$Name,
        [Parameter(Mandatory = $false)][string]$Value = ""
    )
    if ([string]::IsNullOrEmpty($Name)) {
        return
    }
    $e = [char]27
    $bel = [char]7
    $b64 = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($Value))
    [Console]::Write("$e]1337;SetUserVar=$Name=$b64$bel")
}
Set-Alias -Name pawsh_set_user_var -Value Set-PawshUserVar -Scope Global -ErrorAction SilentlyContinue

Set-PawshUserVar -Name "pawsh_shell" -Value "pwsh"
if ($env:USERNAME) {
    Set-PawshUserVar -Name "pawsh_user" -Value $env:USERNAME
} elseif ($env:USER) {
    Set-PawshUserVar -Name "pawsh_user" -Value $env:USER
}
try {
    $hostName = [System.Net.Dns]::GetHostName()
    if ($hostName) {
        Set-PawshUserVar -Name "pawsh_host" -Value $hostName
    }
} catch {}

$global:__pawshOriginalPrompt = $function:prompt
$global:__pawshPromptReady = $false
$global:__pawshHasReadLineHook = $false
$global:__pawshCmdExecuted = $false
$global:__pawshLastError = if ($global:Error.Count -gt 0) { $global:Error[0] } else { $null }

function global:__pawshInstallReadLineHook {
    if ($global:__pawshHasReadLineHook) {
        return
    }
    if (Test-Path Function:\PSConsoleHostReadLine) {
        $global:__pawshHasReadLineHook = $true
        $global:__pawshOriginalReadLine = $function:PSConsoleHostReadLine
        function global:PSConsoleHostReadLine {
            $line = & $global:__pawshOriginalReadLine
            if (-not [string]::IsNullOrWhiteSpace($line)) {
                $global:__pawshCmdExecuted = $true
                [Console]::Write("$([char]27)]133;C$([char]7)")
            }
            return $line
        }
    }
}

function global:prompt {
    $ok = $?
    $lastCode = $global:LASTEXITCODE
    $curErr = if ($global:Error.Count -gt 0) { $global:Error[0] } else { $null }
    $isNewPsErr = ($null -ne $curErr) -and (-not [object]::ReferenceEquals($curErr, $global:__pawshLastError)) -and ($curErr.FullyQualifiedErrorId -notlike 'NativeCommand*')
    $global:__pawshLastError = $curErr

    $e = [char]27
    $bel = [char]7
    $osc = ""
    if ($global:__pawshPromptReady -and (-not $global:__pawshHasReadLineHook -or $global:__pawshCmdExecuted)) {
        $ec = if ($ok) {
            0
        } elseif ($isNewPsErr) {
            1
        } elseif ($null -ne $lastCode -and $lastCode -ne 0) {
            $lastCode
        } else {
            1
        }
        $osc += "$e]133;D;$ec$bel"
    }
    $global:__pawshCmdExecuted = $false
    $global:__pawshPromptReady = $true
    # PowerShell loads PSReadLine when entering the interactive REPL after `-Command` finishes;
    # lazily attach the PSConsoleHostReadLine hook on the first prompt so OSC 133;C fires reliably.
    if (-not $global:__pawshHasReadLineHook) {
        __pawshInstallReadLineHook
    }

    $loc = $executionContext.SessionState.Path.CurrentLocation
    if ($loc.Provider.Name -eq "FileSystem") {
        $hostName = try { [System.Net.Dns]::GetHostName() } catch { "localhost" }
        $uriPath = try {
            ([System.Uri]::new($loc.ProviderPath)).AbsolutePath
        } catch {
            $p = $loc.ProviderPath -replace '\\', '/'
            if (-not $p.StartsWith('/')) { "/$p" } else { $p }
        }
        $osc += "$e]7;file://$hostName$uriPath$bel"
    }
    $osc += "$e]133;A$bel"
    [Console]::Write($osc)

    $global:LASTEXITCODE = $lastCode
    $inner = if ($global:__pawshOriginalPrompt) {
        & $global:__pawshOriginalPrompt
    } else {
        "PS $($loc.Path)> "
    }
    $global:LASTEXITCODE = $lastCode
    "$inner$e]133;B$bel"
}

__pawshInstallReadLineHook
