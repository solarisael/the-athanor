#Requires -Version 7.0
# Build from a clean Windows x64 checkout with Git, Cargo and Inno Setup 6.3+.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$Out,
    [string]$BinDir,
    [string]$Iscc = 'ISCC.exe'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$target = 'windows-x86_64'
$programs = 'athanor', 'athanor-host', 'pulse-proxy', 'athanor-import'

function Assert-NoLinks([string]$Path) {
    for ($part = $Path; $part; $part = Split-Path -Parent $part) {
        if ([IO.File]::GetAttributes($part) -band [IO.FileAttributes]::ReparsePoint) {
            throw "Refusing a linked packaging path: $part"
        }
    }
}

function Copy-Payload([string]$Source, [string]$Relative) {
    Assert-NoLinks $Source
    $dest = Join-Path $bundle $Relative
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($dest))
    [IO.File]::Copy($Source, $dest, $false)
}

# Installed separately from the versioned payload. Start menu shortcuts use the
# Windows inbox shell; never forward credentials through their command lines.
$console = {
    param([Parameter(Mandatory)][ValidateSet('host','pulse','doctor','configure')][string]$Action)

    $ErrorActionPreference = 'Stop'
    $cli = Join-Path $PSScriptRoot 'athanor.exe'
    $root = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Athanor'
    $registry = 'Software\Solarisael\Athanor\CleanCore'

    function Read-ServiceUrl($Prompt) {
        $value = Read-Host $Prompt -AsSecureString

        if (!$value.Length) { throw 'Both URLs are required.' }
        return ConvertFrom-SecureString $value
    }

    function Open-Secret($Encrypted) {
        $secret = ConvertTo-SecureString $Encrypted
        return [Net.NetworkCredential]::new('', $secret).Password
    }

    function Get-Bearer($Key) {
        # The two consoles can race on first launch. Publish only one DPAPI token.
        $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
        $mutex = [Threading.Mutex]::new($false, "Global\Athanor-Bearer-$sid")
        try {
            if (!$mutex.WaitOne(5000)) { throw 'Token initialization busy.' }
            try {
                $protected = $Key.GetValue('Bearer')
                if ($null -eq $protected) {
                    $bytes = [byte[]]::new(32)
                    $rng = [Security.Cryptography.RandomNumberGenerator]::Create()
                    try { $rng.GetBytes($bytes) } finally { $rng.Dispose() }
                    $token = [Convert]::ToBase64String($bytes)
                    $protected = ConvertTo-SecureString $token -AsPlainText -Force | ConvertFrom-SecureString
                    $Key.SetValue('Bearer', $protected)
                }
                return Open-Secret $protected
            } finally {
                $mutex.ReleaseMutex()
            }
        } finally {
            $mutex.Dispose()
        }
    }

    try {
        foreach ($name in 'DATABASE_URL','NATS_URL','ATHANOR_TOKEN','ATHANOR_URL','ATHANOR_BIND',
            'ATHANOR_STATE_DIR','ATHANOR_VAULT_DIR','ATHANOR_ROOMS','PULSE_PORT','PULSE_ROOMS','PULSE_ASSETS') {
            [Environment]::SetEnvironmentVariable($name, $null, 'Process')
        }
        if ($Action -eq 'doctor') {
            & $cli doctor --root $root
            $code = $LASTEXITCODE
            [void](Read-Host 'Press Enter to close')
            exit $code
        }

        $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($registry)
        try {
            if ($Action -ne 'pulse') {
                $state = & $cli status --root $root
                if ($LASTEXITCODE) { throw 'Check the active release.' }

                if (($state | ConvertFrom-Json).mode -eq 'postgres') {
                    $urls = $key.GetValue('Services')

                    if ($null -eq $urls -or $Action -eq 'configure') {
                        Write-Host 'Use a database with the Athanor schema and a NATS server with JetStream enabled.'
                        $db = Read-ServiceUrl 'PostgreSQL connection URL (hidden)'
                        $nats = Read-ServiceUrl 'NATS connection URL (hidden)'
                        $urls = [string[]]@($db, $nats)
                        $key.SetValue('Services', $urls, [Microsoft.Win32.RegistryValueKind]::MultiString)
                        Write-Host 'Saved for this Windows account. New connections use these URLs.'
                    }
                    if ($Action -eq 'host') {
                        $env:DATABASE_URL = Open-Secret $urls[0]
                        $env:NATS_URL = Open-Secret $urls[1]
                    }
                } elseif ($Action -eq 'configure') {
                    Write-Host 'Vault does not use external services.'
                }
            }
            if ($Action -eq 'configure') {
                [void](Read-Host 'Press Enter to close')
                exit 0
            }
            $env:ATHANOR_TOKEN = Get-Bearer $key
        } finally {
            $key.Dispose()
        }

        Write-Host "Athanor $Action - Ctrl+C to stop"
        & $cli run --root $root $Action
        if ($LASTEXITCODE) { throw 'Console stopped.' }
    } catch {
        Write-Host 'Athanor could not complete this action. Run Athanor Doctor. For PostgreSQL, check both services and use Change service URLs.'
        [void](Read-Host 'Press Enter to close')
        exit 1
    } finally {
        $env:ATHANOR_TOKEN = $null
        $env:DATABASE_URL = $null
        $env:NATS_URL = $null
    }
}

if (!$IsWindows) { throw 'Use a Windows x64 builder.' }
$compiler = (Get-Command -Name $Iscc -CommandType Application).Source
$outDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
[void][IO.Directory]::CreateDirectory($outDir)
Assert-NoLinks $outDir

if (Get-ChildItem -LiteralPath $outDir -Force) { throw 'Choose an empty output directory.' }

if (!$BinDir) {
    $cargoTarget = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $repo 'target' }
    $triple = 'x86_64-pc-windows-msvc'
    $bins = foreach ($program in $programs) { '--bin'; $program }
    & cargo build --locked --release --manifest-path "$repo\Cargo.toml" --target-dir $cargoTarget --target $triple @bins
    if ($LASTEXITCODE) { throw 'Cargo failed to build the Windows binaries.' }

    $BinDir = Join-Path $cargoTarget $triple 'release'
}

$BinDir = (Get-Item -LiteralPath $BinDir).FullName
$assets = & git -C $repo ls-files --error-unmatch -- 'pulse/src/*' 'adapters/*.ts' 'crates/*/sql/install.sql' ':(exclude)adapters/*/tests/*'
if ($LASTEXITCODE) { throw 'Could not enumerate tracked runtime assets.' }
if ($assets -cnotcontains 'crates/proof-receipts/sql/install.sql') { throw 'Missing proof receipt SQL.' }

# Do not interpolate an unvalidated version into paths or preprocessor directives.
$stage = (New-Item -ItemType Directory -Path (Join-Path $outDir ([guid]::NewGuid().ToString('N')))).FullName
$bundle = Join-Path $stage 'bundle'
$sums = Join-Path $stage 'SHA256SUMS'
$cli = Join-Path $BinDir 'athanor.exe'
try {
    foreach ($program in $programs) {
        Copy-Payload (Join-Path $BinDir "$program.exe") "bin/$program.exe"
    }
    $files = 'LICENSE', 'NOTICE', 'package.json', 'bun.lock', 'installer/keeper-session.ts', 'pulse/index.html', 'substrate/schema_v1.sql'
    foreach ($file in $files + $assets) {
        Copy-Payload (Join-Path $repo $file) $file
    }

    & $cli manifest build --bundle $bundle --version $Version --target $target --sums $sums
    if ($LASTEXITCODE) { throw 'The release manifest could not be built.' }
    & $cli manifest verify --bundle $bundle
    if ($LASTEXITCODE) { throw 'The Windows bundle failed verification.' }

    $release = (Get-Content -LiteralPath "$bundle\release-manifest.json" -Raw | ConvertFrom-Json).version
    $name = "athanor-$release-$target"
    [IO.File]::WriteAllText("$stage\windows-console.ps1", $console.ToString(), [Text.Encoding]::UTF8)
    & $compiler "/DReleaseVersion=$release" "/DBundleDir=$bundle" "/O$stage" "/F$name-setup" "$PSScriptRoot\athanor.iss"
    if ($LASTEXITCODE) { throw 'Inno Setup failed to compile the installer.' }

    & $cli manifest verify --bundle $bundle
    if ($LASTEXITCODE) { throw 'The bundle changed during packaging.' }

    [IO.Directory]::Move($bundle, (Join-Path $outDir $name))
    [IO.File]::Move($sums, (Join-Path $outDir 'SHA256SUMS'))
    [IO.File]::Move("$stage\$name-setup.exe", "$outDir\$name-setup.exe")
} finally {
    Remove-Item -LiteralPath $stage -Recurse -Force
}
