<#
.SYNOPSIS
Fabrique le dossier portable VODKA AMD : launcher, moteur, shaders et composants AMD.
.DESCRIPTION
Les reglages, sauvegardes et caches deja presents dans la destination sont gardes.
Rien n'est ecrit dans l'installation officielle, qui fournit seulement le pack de
shaders de la meme version et les composants deja verifies.
#>
[CmdletBinding()]
param(
    [string]$Destination = (Join-Path (Split-Path (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path) 'VODKA AMD'),
    # Dossier d'une VODKA officielle de la meme version.
    [Parameter(Mandatory)][string]$Officiel,
    # Reprend les programmes deja compiles.
    [switch]$SansCompiler,
    # Cree aussi dist\vodka-amd-win64.zip et SHA256SUMS.txt pour une release GitHub.
    [switch]$Publication
)

$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSVersion.Major -lt 7) { throw 'Lancez ce script avec PowerShell 7 (pwsh).' }
$depot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$Destination = [IO.Path]::GetFullPath($Destination, $PWD.Path).TrimEnd('\')
# Windows ignore la casse : VODKA-AMD et vodka-amd sont le meme dossier.
if ("$Destination\".StartsWith("$depot\", [StringComparison]::OrdinalIgnoreCase)) {
    throw "La destination doit etre hors du code source ($depot)."
}
$launcher = Join-Path $depot 'launcher'
$moteur = Join-Path $depot 'target\x86_64-pc-windows-msvc\release\vodka.exe'
$programme = Join-Path $depot 'target\launcher\release\larp-launcher.exe'

function Invoke-Etape([string]$Dossier, [scriptblock]$Commande) {
    Push-Location $Dossier
    try {
        & $Commande
        if ($LASTEXITCODE -ne 0) { throw "Echec dans $Dossier (code $LASTEXITCODE)." }
    } finally { Pop-Location }
}

if (-not $SansCompiler) {
    # Les deux programmes portent la meme empreinte : le launcher s'en sert pour les mises a jour.
    $commit = (& git -C $depot rev-parse HEAD)
    if ($LASTEXITCODE -ne 0) { throw 'Commit introuvable.' }
    $empreinte = '{0}-{1}' -f $commit.Substring(0, 12), [DateTime]::UtcNow.ToString('yyyyMMddHHmmss')
    # Aucun chemin personnel dans les programmes publies.
    $cargo = $env:CARGO_HOME ? $env:CARGO_HOME : (Join-Path $HOME '.cargo')
    $rustup = $env:RUSTUP_HOME ? $env:RUSTUP_HOME : (Join-Path $HOME '.rustup')
    $chemins = @("--remap-path-prefix=$HOME=home", "--remap-path-prefix=$rustup=rustup", "--remap-path-prefix=$cargo=cargo",
        "--remap-path-prefix=$depot=vodka-amd", '-Clink-arg=/PDBALTPATH:%_PDB%')
    $avant = $env:RUSTFLAGS, $env:CARGO_ENCODED_RUSTFLAGS, $env:CARGO_TARGET_DIR, $env:VODKA_BUILD_ID
    try {
        $env:VODKA_BUILD_ID = $empreinte
        $env:RUSTFLAGS = $null
        $env:CARGO_ENCODED_RUSTFLAGS = (@('-Ctarget-cpu=x86-64-v3') + $chemins) -join [char]31
        # Le launcher se compile en meme temps, dans son propre processus et son propre dossier.
        $tache = Start-Job -ArgumentList $launcher, ($chemins -join [char]31), (Join-Path $depot 'target\launcher') {
            param($launcher, $options, $cible)
            $env:CARGO_ENCODED_RUSTFLAGS = $options
            $env:CARGO_TARGET_DIR = $cible
            foreach ($etape in @(
                    @{ Dossier = $launcher; Commande = { pnpm install --frozen-lockfile } },
                    @{ Dossier = $launcher; Commande = { pnpm run build } },
                    @{ Dossier = "$launcher\src-tauri"; Commande = { cargo build --release --locked } })) {
                Set-Location $etape.Dossier
                & $etape.Commande 2>&1 | ForEach-Object { "$_" }
                if ($LASTEXITCODE -ne 0) { throw "Echec dans $($etape.Dossier) (code $LASTEXITCODE)." }
            }
        }
        Invoke-Etape $depot { cargo build --release --locked -p larp --target x86_64-pc-windows-msvc }
        Receive-Job $tache -Wait -ErrorAction Stop
        if ($tache.State -ne 'Completed') { throw 'Le launcher ne se compile pas.' }
    } finally {
        if ($tache) { Remove-Job $tache -Force }
         $env:RUSTFLAGS, $env:CARGO_ENCODED_RUSTFLAGS, $env:CARGO_TARGET_DIR, $env:VODKA_BUILD_ID = $avant }
}

# Le pack officiel doit etre exactement celui que ce code attend.
$pack = Join-Path $Officiel 'shader-replace'
$attendu = [regex]::Match((Get-Content -Raw (Join-Path $launcher 'src-tauri\src\pcsetup.rs')),
    'SHADER_PACK_SHA256: &str = "([0-9a-f]{64})"').Groups[1].Value
$noms = [string[]]@(Get-ChildItem $pack -Recurse -File |
    ForEach-Object { [IO.Path]::GetRelativePath($pack, $_.FullName).Replace('\', '/') })
[Array]::Sort($noms, [StringComparer]::Ordinal)
$calcul = [Security.Cryptography.IncrementalHash]::CreateHash('SHA256')
foreach ($nom in $noms) {
    $calcul.AppendData([Text.Encoding]::UTF8.GetBytes($nom + "`0"))
    $calcul.AppendData([Security.Cryptography.SHA256]::HashData([IO.File]::ReadAllBytes((Join-Path $pack $nom))))
}
$obtenu = [Convert]::ToHexString($calcul.GetHashAndReset()).ToLowerInvariant()
if ($obtenu -ne $attendu) { throw "Le pack de shaders de '$Officiel' n'est pas celui de cette version." }

foreach ($nom in 'vodka.exe', 'vodka-launcher.exe') {
    $cible = Join-Path $Destination $nom
    if (Get-CimInstance Win32_Process -Filter "Name='$nom'" | Where-Object ExecutablePath -EQ $cible) {
        throw "Fermez $cible avant de refaire le paquet."
    }
}
New-Item -ItemType Directory -Force $Destination | Out-Null
Copy-Item $moteur (Join-Path $Destination 'vodka.exe') -Force
Copy-Item $programme (Join-Path $Destination 'vodka-launcher.exe') -Force
foreach ($nom in 'LICENSE', 'README.md', 'CHANGELOG.md') { Copy-Item (Join-Path $depot $nom) $Destination -Force }
New-Item -ItemType Directory -Force (Join-Path $Destination 'scripts') | Out-Null
Copy-Item (Join-Path $depot 'scripts\get-runtimes.ps1') (Join-Path $Destination 'scripts') -Force
foreach ($dossier in 'shader-replace', 'licenses') {
    Copy-Item (Join-Path $Officiel $dossier) $Destination -Recurse -Force
}
# Seulement les composants utiles a une Radeon.
foreach ($nom in 'D3D12', 'fsr', 'xess', 'SDL3.dll', 'sdl3-license.txt') {
    $source = Join-Path $Officiel $nom
    if (Test-Path $source) { Copy-Item $source $Destination -Recurse -Force }
}
# Mode portable : reglages et sauvegardes restent dans ce dossier.
$marque = Join-Path $Destination 'vodka-portable.txt'
if (-not (Test-Path $marque)) { New-Item -ItemType File $marque | Out-Null }
@'
VODKA AMD : version modifiee de VODKA, specialisee pour les cartes AMD Radeon.
Ce n'est pas une version officielle. Code source : https://github.com/Zxldrok/Vodka-AMD

VODKA AMD: a modified VODKA made for AMD Radeon cards.
This is not an official version. Source code: https://github.com/Zxldrok/Vodka-AMD

VODKA : skuza et ses contributeurs / and contributors, https://github.com/skuza-oss/vodka
Correctifs Radeon / Radeon fixes: VGLALALA/vodka-rdna
Licence / License: GPL-3.0-or-later (LICENSE)
'@ | Set-Content (Join-Path $Destination 'LISEZMOI.txt')
Write-Host "Pret : $Destination"

if ($Publication) {
    # Seulement les fichiers du programme : ni reglages, ni sauvegardes, ni composants tiers.
    $dist = Join-Path $depot 'dist'
    New-Item -ItemType Directory -Force $dist | Out-Null
    $zip = Join-Path $dist 'vodka-amd-win64.zip'
    if (Test-Path $zip) { Remove-Item $zip }
    $fichiers = @('vodka.exe', 'vodka-launcher.exe', 'LICENSE', 'README.md', 'CHANGELOG.md', 'LISEZMOI.txt',
        'vodka-portable.txt', 'scripts/get-runtimes.ps1')
    $fichiers += 'Archivo-OFL.txt', 'D3D12MA-LICENSE.txt', 'D3D12MA-NOTICES.txt', 'NIS-LICENSE.txt',
        'VI-Ultrawide-CREDITS.txt' | ForEach-Object { "licenses/$_" }
    $fichiers += $noms | ForEach-Object { "shader-replace/$_" }
    $archive = [IO.Compression.ZipFile]::Open($zip, 'Create')
    try {
        foreach ($nom in $fichiers) {
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, (Join-Path $Destination $nom), $nom, 'SmallestSize')
        }
    } finally { $archive.Dispose() }
    $somme = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLowerInvariant()
    "$somme  vodka-amd-win64.zip`n" | Set-Content -NoNewline (Join-Path $dist 'SHA256SUMS.txt')
    Write-Host "Publication : $zip"
}
