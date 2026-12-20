[CmdletBinding()]
param([string]$Archivo)

$ErrorActionPreference = 'Stop'
$release = 'https://github.com/namazso/PawnIO.Modules/releases/download/0.2.12/release_0_2_12.zip'
$archiveHash = '09698897CE19B92F1043A2E322CFCF0B1FE823E0B576971B178A65244FB0AF9D'
$moduleHash = '91F9B4B1C39E3D399CE48477A89D8F6BD3E58A2241064A4DAEC3A1513DFF56E5'
$assets = Join-Path $PSScriptRoot 'assets'
$module = Join-Path $assets 'SmbusPIIX4.bin'

if (Test-Path -LiteralPath $module) {
    if ((Get-FileHash -LiteralPath $module -Algorithm SHA256).Hash -ne $moduleHash) {
        throw 'Ya hay un módulo distinto. Aparta ese archivo antes de preparar el módulo oficial.'
    }
    Write-Output 'El módulo oficial ya está disponible.'
    return
}

$nonce = [guid]::NewGuid().ToString('N')
$temporaryArchive = Join-Path $assets "pawnio-$nonce.zip"
$temporaryModule = Join-Path $assets "pawnio-$nonce.tmp"
$download = !$Archivo

try {
    if ($download) {
        Invoke-WebRequest -Uri $release -OutFile $temporaryArchive
        $Archivo = $temporaryArchive
    }
    if ((Get-FileHash -LiteralPath $Archivo -Algorithm SHA256).Hash -ne $archiveHash) {
        throw 'El archivo no coincide con la publicación oficial de PawnIO.Modules 0.2.12.'
    }
    $zip = [IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $Archivo).Path)
    try {
        $entry = $zip.GetEntry('SmbusPIIX4.bin')
        if (!$entry) { throw 'El archivo oficial no contiene SmbusPIIX4.bin.' }
        [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $temporaryModule)
    } finally {
        $zip.Dispose()
    }
    if ((Get-FileHash -LiteralPath $temporaryModule -Algorithm SHA256).Hash -ne $moduleHash) {
        throw 'El módulo extraído no pasó la verificación SHA-256.'
    }
    Move-Item -LiteralPath $temporaryModule -Destination $module
    Write-Output 'Módulo oficial de PawnIO preparado.'
} finally {
    if (Test-Path -LiteralPath $temporaryModule) { Remove-Item -LiteralPath $temporaryModule }
    if ($download -and (Test-Path -LiteralPath $temporaryArchive)) { Remove-Item -LiteralPath $temporaryArchive }
}
