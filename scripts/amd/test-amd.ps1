<#
.SYNOPSIS
Compare des variantes AMD de VODKA dans la meme scene, sans toucher a l'installation.
.DESCRIPTION
Chaque lancement utilise une copie neuve des sauvegardes et un cache separe,
dans le dossier voisin vodka-amd-test, hors du depot. Rien n'est ecrit dans les
donnees de l'installation. Quittez le jeu normalement pour obtenir le resultat.

Faites un premier passage de chauffe par variante (-Chauffe), puis comparez.
.EXAMPLE
.\scripts\amd\test-amd.ps1 -Variante amd -Preparer
.EXAMPLE
.\scripts\amd\test-amd.ps1 -Variante amd -Chauffe
.EXAMPLE
.\scripts\amd\test-amd.ps1 -Resume
#>
[CmdletBinding(DefaultParameterSetName = 'Lancer')]
param(
    # officiel : exe installe. temoin : cet exe, optimisations de shaders eteintes.
    # amd : reglages AMD par defaut. memoire : amd + tas graphique ecrit en VRAM.
    # memoire-max : memoire + objets ecrits en VRAM.
    # economie : amd + memoire partagee et RAM liberee plus tot.
    # textures : amd + textures invisibles liberees d'abord.
    [Parameter(ParameterSetName = 'Lancer', Mandatory)]
    [ValidateSet('officiel', 'temoin', 'amd', 'memoire', 'memoire-max', 'economie', 'textures')]
    [string]$Variante,
    [Parameter(ParameterSetName = 'Lancer')][switch]$Chauffe,
    [Parameter(ParameterSetName = 'Lancer')][switch]$Diagnostic,
    # Traduit les shaders de la variante sans lancer le jeu.
    [Parameter(ParameterSetName = 'Lancer')][switch]$Preparer,
    [Parameter(ParameterSetName = 'Resume', Mandatory)][switch]$Resume,
    [Parameter(ParameterSetName = 'Analyser', Mandatory)][string]$Journal,
    # Secondes ignorees apres l'arrivee dans le monde, puis secondes mesurees.
    [int]$Attente = 30,
    [int]$Mesure = 120
)

$ErrorActionPreference = 'Stop'
$depot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$travail = Join-Path (Split-Path $depot) 'vodka-amd-test'
$csv = Join-Path $travail 'resultats.csv'
$invariant = [Globalization.CultureInfo]::InvariantCulture

function Get-Resultat([string]$Chemin) {
    $debut = $null
    $images = 0.0; $duree = 0.0; $fps = @(); $p99 = @(); $saccades = 0; $perte = $false
    foreach ($ligne in [IO.File]::ReadLines($Chemin)) {
        if ($ligne -match 'device removal|host GPU failure') { $perte = $true }
        if ($ligne -notmatch '^(\d{4}-\d\d-\d\dT[\d:.]+)Z') { continue }
        $t = [datetime]::Parse($Matches[1], $invariant)
        if ($ligne -match 'larp_gpu::host: ([\d.]+) fps, ([\d.]+) ms/frame .*?(\d+) draws/frame') {
            $f = [double]::Parse($Matches[1], $invariant)
            if (-not $debut -and [int]$Matches[3] -ge 3000) { $debut = $t }
            if ($debut) {
                $s = ($t - $debut).TotalSeconds
                if ($s -ge $Attente -and $s -le $Attente + $Mesure) { $fps += $f }
            }
        } elseif ($debut) {
            $s = ($t - $debut).TotalSeconds
            if ($s -lt $Attente -or $s -gt $Attente + $Mesure) { continue }
            if ($ligne -match 'hitch: frame interval') { $saccades++ }
            if ($ligne -match 'times between presents .*99th ([\d.]+)') {
                $p99 += [double]::Parse($Matches[1], $invariant)
            }
        }
    }
    $tri = @($fps | Sort-Object)
    [pscustomobject]@{
        FpsMoyen = if ($fps) { [math]::Round(($fps | Measure-Object -Average).Average, 1) }
        FpsPire5s = if ($tri) { $tri[0] }
        P99ms = if ($p99) { [math]::Round(($p99 | Measure-Object -Average).Average, 1) }
        Saccades = $saccades
        Mesures = $fps.Count
        BlocageGPU = $perte
    }
}

if ($PSCmdlet.ParameterSetName -eq 'Analyser') { Get-Resultat (Resolve-Path $Journal).Path; return }
if ($Resume) {
    if (-not (Test-Path $csv)) { throw 'Aucun resultat pour le moment.' }
    Import-Csv $csv | Format-Table -AutoSize
    return
}

if ($PSVersionTable.PSVersion.Major -lt 7) { throw 'Lancez ce script avec PowerShell 7 (pwsh).' }
$actifs = @(Get-CimInstance Win32_Process -Filter "Name='vodka.exe'")
if ($actifs | Where-Object CommandLine -Match ' (prepare-shaders|translate) ') {
    throw 'Une preparation de shaders est en cours. Attendez sa fin, puis relancez.'
}
if ($actifs) { throw 'Fermez le jeu avant de lancer un test.' }
$reglages = Join-Path $env:APPDATA 'app.skuza.vodka'
$config = Get-Content (Join-Path $reglages 'launcher-config.json') -Raw | ConvertFrom-Json
$jeu = Join-Path $config.paths.gameDir 'game_scarlett_master.exe'
if (-not (Test-Path $jeu)) { throw "Jeu introuvable : $jeu" }
$installe = Split-Path $config.paths.larpExe

if ($Variante -eq 'officiel') {
    $racine = $installe
} else {
    $sortie = Join-Path $depot 'target\x86_64-pc-windows-msvc\release\vodka.exe'
    if (-not (Test-Path $sortie)) { throw 'Compilez d''abord : vodka.exe est absent de target.' }
    $racine = Join-Path $travail 'app'
    New-Item -ItemType Directory -Force $racine | Out-Null
    Copy-Item $sortie $racine -Force
    # Les DLL de Microsoft, AMD et Intel deja verifiees par le launcher.
    foreach ($nom in 'D3D12', 'fsr', 'xess', 'SDL3.dll', 'shader-replace') {
        $source = Join-Path $installe $nom
        if (Test-Path $source) { Copy-Item $source $racine -Recurse -Force }
    }
}

$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$passage = Join-Path $travail "passages\$stamp-$Variante"
New-Item -ItemType Directory -Force $passage | Out-Null
Copy-Item (Join-Path $config.paths.dataDir '*') (New-Item -ItemType Directory (Join-Path $passage 'data')) -Recurse
$cache = Join-Path $travail 'cache'
New-Item -ItemType Directory -Force $cache | Out-Null

$variables = @{
    LARP_LOG = 'info'
    NO_COLOR = '1'
    LARP_DATA_DIR = Join-Path $passage 'data'
    LARP_CACHE_DIR = $cache
    LARP_SHADER_REPLACE = Join-Path $racine 'shader-replace'
    LARP_FSR_PATH = Join-Path $racine 'fsr'
    LARP_XESS_PATH = Join-Path $racine 'xess'
    LARP_NO_MODS = '1'
    LARP_RAIN_FIX = if ($config.launch.rainFix) { '1' } else { '0' }
}
$possede = @(
    if ($config.launch.ultimateEdition) { '9PN4LLBR8RCH' }
    if ($config.launch.viceCityPack) { '9PLVSSH8849X' }
)
if ($possede) { $variables.LARP_OWNED = $possede -join ',' }
if ($config.launch.resolution -ne 'default') {
    $variables.LARP_RESOLUTION = $config.launch.resolution
} else {
    # Comme le launcher : l'ecran principal de ce PC.
    $ecran = Get-CimInstance Win32_VideoController | Where-Object CurrentHorizontalResolution | Select-Object -First 1
    if ($ecran) { $variables.LARP_RESOLUTION = "$($ecran.CurrentHorizontalResolution)x$($ecran.CurrentVerticalResolution)" }
}
if (-not $config.launch.asyncCompute) { $variables.LARP_ASYNC_COMPUTE = '0' }
if ($Diagnostic) { $variables.LARP_D3D12_DRED = '1' }
switch ($Variante) {
    'temoin' { $variables.LARP_LOOP_EXIT = '0'; $variables.LARP_UNIFORM_FIRST_LANE = '0' }
    'economie' { $variables.LARP_ALIAS_SHARE = '1'; $variables.LARP_MEMORY_SAVER = '1' }
    'textures' { $variables.LARP_SMART_TRIM = '1'; $variables.LARP_VIEW_RESIDENCY = '1' }
    'memoire' { $variables.LARP_HEAP_DIRECT = '1' }
    'memoire-max' { $variables.LARP_HEAP_DIRECT = '1'; $variables.LARP_OBJECT_DIRECT = '1' }
}

$info = [Diagnostics.ProcessStartInfo]::new((Join-Path $racine 'vodka.exe'))
$info.WorkingDirectory = $racine
$info.UseShellExecute = $false
$info.RedirectStandardError = $true
foreach ($cle in @($info.Environment.Keys | Where-Object { $_ -like 'LARP_*' })) { [void]$info.Environment.Remove($cle) }
foreach ($cle in $variables.Keys) { $info.Environment[$cle] = [string]$variables[$cle] }
$arguments = if ($Preparer) {
    $variables.Remove('LARP_RAIN_FIX')
    [void]$info.Environment.Remove('LARP_RAIN_FIX')
    'prepare-shaders', $config.paths.gameDir, '--console', $config.launch.console
} else {
    'run', $jeu, '--execute', '--console', $config.launch.console, '--', '-skipToIIS'
}
foreach ($a in $arguments) { $info.ArgumentList.Add($a) }

$journal = Join-Path $passage 'vodka.log'
if ($Preparer) {
    Write-Host "Variante : $Variante. Traduction des shaders, sans lancer le jeu."
} else {
    Write-Host "Variante : $Variante. Chargez la meme sauvegarde et refaites le meme trajet."
    Write-Host "Mesure : $Mesure s, $Attente s apres l'arrivee dans le monde. Quittez ensuite le jeu."
}
$processus = [Diagnostics.Process]::Start($info)
$fichier = [IO.StreamWriter]::new($journal)
$fichier.AutoFlush = $true
try {
    while ($null -ne ($ligne = $processus.StandardError.ReadLine())) { $fichier.WriteLine($ligne) }
} finally { $fichier.Dispose() }
$processus.WaitForExit()
if ($Preparer) {
    Write-Host "Code de sortie : $($processus.ExitCode). Journal : $journal"
    exit $processus.ExitCode
}

$r = Get-Resultat $journal
$r | Format-List
if (-not $Chauffe) {
    $r | Select-Object @{ n = 'Date'; e = { $stamp } }, @{ n = 'Variante'; e = { $Variante } }, * |
        Export-Csv $csv -Append -NoTypeInformation
}
Write-Host "Journal : $journal"
