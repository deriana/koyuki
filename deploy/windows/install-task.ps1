<#
.SYNOPSIS
    Register koyukid.exe as a user logon Scheduled Task on Windows.
.EXAMPLE
    .\deploy\windows\install-task.ps1 -BinaryPath "$env:USERPROFILE\.cargo\bin\koyukid.exe"
#>
param(
    [string]$BinaryPath = "$env:USERPROFILE\.cargo\bin\koyukid.exe",
    [string]$TaskName = "KoyukiCoreDaemon"
)

if (-not (Test-Path $BinaryPath)) {
    Write-Error "koyukid.exe not found at $BinaryPath. Build or install it first (`cargo install --path crates/koyukid`)."
    exit 1
}

# Run via headless conhost so koyukid stays hidden in the background without a console window.
$action = New-ScheduledTaskAction -Execute "conhost.exe" -Argument "--headless `"$BinaryPath`" --auto-init"
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $env:USERNAME
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit (New-TimeSpan -Days 0) -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1)

Register-ScheduledTask -TaskName $TaskName -Action $action -Trigger $trigger -Settings $settings -Description "Koyuki Core P2P Daemon (non-VPN)" -Force
Write-Host "Registered Windows Scheduled Task '$TaskName' pointing to $BinaryPath"
