# Ejecutar en PowerShell 7 con la misma cuenta que usa Aura.
[CmdletBinding()]
param([switch]$Comprobar)

$ErrorActionPreference = 'Stop'
$serviceName = 'AuraRam'
$folder = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'AuraRGB'
$worker = Join-Path $folder 'aura-ram.exe'
$tray = Join-Path $folder 'aura.exe'
$source = Join-Path $PSScriptRoot 'target\release\aura.exe'
$profile = Join-Path $env:APPDATA 'aura\aura.cfg'
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$binaryPath = '"{0}" --service "{1}" {2}' -f $worker,$profile,$identity.User.Value
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$runValue = '"{0}" --tray' -f $tray

if (!(Test-Path -LiteralPath $source -PathType Leaf)) {
    throw 'Compila Aura en modo release antes de instalar.'
}
if (!(Get-Service -Name PawnIO -ErrorAction SilentlyContinue)) {
    throw 'Falta el controlador PawnIO.'
}
if ((Test-Path -LiteralPath $folder) -and ((Get-Item -LiteralPath $folder).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw 'El directorio de Aura es un punto de reanálisis. Revisa la instalación.'
}
$existing = Get-CimInstance Win32_Service -Filter "Name='AuraRam'"
if ($existing -and ($existing.PathName -ne $binaryPath -or $existing.StartName -ne 'LocalSystem')) {
    throw 'El servicio instalado pertenece a otra cuenta o usa una ruta distinta.'
}
if ($Comprobar) {
    $operation = if ($existing) { 'Actualizar' } else { 'Instalar' }
    [pscustomobject]@{ Operacion = $operation; Origen = $source; Destino = $folder; Perfil = $profile }
    return
}
if (!([Security.Principal.WindowsPrincipal]$identity).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Abre PowerShell 7 como administrador para instalar Aura.'
}
if (Get-Process -Name aura -ErrorAction SilentlyContinue | Where-Object Path -eq $tray) {
    throw 'Sal de Aura desde la bandeja y vuelve a ejecutar el instalador.'
}

if (!(Test-Path -LiteralPath $folder)) { New-Item -ItemType Directory -Path $folder | Out-Null }
$stage = Join-Path $folder ('.actualizacion-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $stage | Out-Null
$validated = Join-Path $stage 'nuevo.exe'
$workerBackup = Join-Path $stage 'aura-ram.exe'
$trayBackup = Join-Path $stage 'aura.exe'
$log = Join-Path $folder 'servicio-ram.log'
$channelLog = Join-Path $folder 'canal-ram.log'
$serviceCreated = $false
$workerChanged = $false
$trayChanged = $false
$runChanged = $false
$serviceStopped = $false
$committed = $false
$wasRunning = $existing.State -eq 'Running'

try {
    Copy-Item -LiteralPath $source -Destination $validated
    if ((Get-FileHash $source).Hash -ne (Get-FileHash $validated).Hash) { throw 'La copia no coincide con el ejecutable.' }
    $check = Start-Process -FilePath $validated -ArgumentList '--init-profile' -WindowStyle Hidden -PassThru -Wait
    if ($check.ExitCode) { throw "El perfil de Aura no pudo abrirse o crearse en $profile." }

    if ($existing) {
        Stop-Service -Name $serviceName
        $serviceStopped = $true
    }
    if (Test-Path -LiteralPath $worker) { Move-Item -LiteralPath $worker -Destination $workerBackup }
    $workerChanged = $true
    Copy-Item -LiteralPath $validated -Destination $worker
    if (Test-Path -LiteralPath $tray) { Move-Item -LiteralPath $tray -Destination $trayBackup }
    $trayChanged = $true
    Copy-Item -LiteralPath $validated -Destination $tray

    if (!$existing) {
        New-Service -Name $serviceName -DisplayName 'Aura - Iluminación del PC' -BinaryPathName $binaryPath -StartupType Automatic -DependsOn PawnIO -Description 'Restaura y sincroniza la iluminación al iniciar Windows.' | Out-Null
        $serviceCreated = $true
    }
    $started = Get-Date
    Start-Service -Name $serviceName
    $confirmed = $false
    do {
        Start-Sleep -Milliseconds 250
        if ((Test-Path -LiteralPath $channelLog) -and (Get-Item -LiteralPath $channelLog).LastWriteTime -ge $started) {
            throw "El canal de AuraRam falló. Revisa $channelLog."
        }
        if ((Test-Path -LiteralPath $log) -and (Get-Item -LiteralPath $log).LastWriteTime -ge $started) {
            $lines = Get-Content -LiteralPath $log
            $confirmed = [bool](($lines -match '^[+!] RAM ') -or ($lines -match '^[+!] Placa '))
        }
    } until ($confirmed -or (Get-Date) -ge $started.AddSeconds(30))
    if (!$confirmed) { throw "El servicio no confirmó que pudo cargar el perfil. Revisa $log." }

    if (!$existing) {
        if (!(Test-Path -LiteralPath $runKey)) { New-Item -Path $runKey -Force | Out-Null }
        $oldRun = Get-ItemPropertyValue -LiteralPath $runKey -Name aura -ErrorAction SilentlyContinue
        Set-ItemProperty -LiteralPath $runKey -Name aura -Value $runValue
        $runChanged = $true
    }
    $committed = $true
    Write-Output "Aura disponible en $tray"
} catch {
    if ($serviceCreated -or $serviceStopped) { Stop-Service -Name $serviceName -ErrorAction SilentlyContinue }
    if ($serviceCreated) {
        sc.exe delete $serviceName | Out-Null
        if ($LASTEXITCODE) { Write-Warning 'Windows no pudo retirar el servicio recién creado.' }
    }
    if ($trayChanged) {
        if (Test-Path -LiteralPath $tray) { Remove-Item -LiteralPath $tray }
        if (Test-Path -LiteralPath $trayBackup) { Move-Item -LiteralPath $trayBackup -Destination $tray }
    }
    if ($workerChanged) {
        if (Test-Path -LiteralPath $worker) { Remove-Item -LiteralPath $worker }
        if (Test-Path -LiteralPath $workerBackup) { Move-Item -LiteralPath $workerBackup -Destination $worker }
    }
    if ($runChanged) {
        if ($null -eq $oldRun) { Remove-ItemProperty -LiteralPath $runKey -Name aura }
        else { Set-ItemProperty -LiteralPath $runKey -Name aura -Value $oldRun }
    }
    if ($wasRunning -and $serviceStopped) { Start-Service -Name $serviceName }
    throw
} finally {
    Remove-Item -LiteralPath $validated -ErrorAction SilentlyContinue
    # If rollback itself failed, keep the originals in the staging directory.
    if ($committed) {
        Remove-Item -LiteralPath $workerBackup,$trayBackup -ErrorAction SilentlyContinue
    }
    if (!(Get-ChildItem -LiteralPath $stage -Force)) { Remove-Item -LiteralPath $stage }
}
