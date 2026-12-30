# package.ps1 -- build the product graph and create a local Velopack release.
# ASCII only: Windows PowerShell 5.1 reads BOM-less scripts with the active ANSI code page.

[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][ValidatePattern('^\d+\.\d+\.\d+([-.][0-9A-Za-z.-]+)?$')][string]$Version,
    # Final public identity since the alpha: install root %LOCALAPPDATA%\gloof and the
    # Apps & Features key 'gloof'. B1 probes pass the disposable '-PackageId gloof.velopack-probe
    # -Channel b1' explicitly; the core's probe mode only accepts that disposable identity.
    [ValidatePattern('^gloof(\.[a-z0-9-]+)?$')][string]$PackageId = 'gloof',
    [ValidatePattern('^[a-z0-9]+$')][string]$Channel = 'beta',
    [string]$OutputDirectory = '',
    [string]$AzureTrustedSignFile = '',
    # Release notes: packaging/release-notes/<Version>.md by default. Velopack writes
    # them into the channel's manifest, where Settings reads them. Required for the public identity.
    [string]$ReleaseNotes = '',
    [switch]$SkipBuild
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$expectedVpkVersion = '1.2.161'
$expectedDotnetVersion = '10.0.400'
# Same scanners as the CI's supply-chain jobs (.github/workflows/*.yml), so a release refuses what
# the CI refuses.
$expectedCargoAuditVersion = '0.22.2'
$expectedCargoDenyVersion = '0.20.2'
$expectedCargoAboutVersion = '0.9.3'
$staticCrtRustflags = '-C target-feature=+crt-static'
$expectedProductBinaries = @(
    'gloof-core.exe',
    'gloof-jumplist.exe',
    'gloof-rescue.exe'
)

function Invoke-Checked {
    param(
        [Parameter(Mandatory = $true)][string]$Command,
        [Parameter(Mandatory = $true)][string[]]$Arguments
    )
    & $Command @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "Command failed ($LASTEXITCODE): $Command $($Arguments -join ' ')"
    }
}

# The newest signtool of the Windows SDK, only used to remove a signature.
function Get-SignTool {
    $found = @(Get-ChildItem -Path "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
        Sort-Object { [version]$_.Directory.Parent.Name } -Descending)
    if ($found.Count -eq 0) { throw 'signtool.exe not found: a signed release needs the Windows SDK.' }
    return $found[0].FullName
}

function Get-GlobalPackagesDirectory {
    $line = (& dotnet nuget locals global-packages --list | Select-Object -First 1)
    if ($line -notmatch '^.+?:\s*(.+)$') {
        throw 'Unable to resolve the NuGet global-packages directory.'
    }
    return [IO.Path]::GetFullPath($Matches[1].Trim())
}

$repoRoot = [IO.Path]::GetFullPath($PSScriptRoot)
if ([string]::IsNullOrWhiteSpace($OutputDirectory)) {
    $OutputDirectory = Join-Path $repoRoot "artifacts\velopack\$Channel"
}
elseif (-not [IO.Path]::IsPathRooted($OutputDirectory)) {
    $OutputDirectory = Join-Path $repoRoot $OutputDirectory
}
$OutputDirectory = [IO.Path]::GetFullPath($OutputDirectory)

# Checked before the build: a public release never ships without its notes.
if ([string]::IsNullOrWhiteSpace($ReleaseNotes)) {
    $ReleaseNotes = Join-Path $repoRoot "packaging\release-notes\$Version.md"
}
elseif (-not [IO.Path]::IsPathRooted($ReleaseNotes)) {
    $ReleaseNotes = Join-Path $repoRoot $ReleaseNotes
}
$ReleaseNotes = [IO.Path]::GetFullPath($ReleaseNotes)
if (-not [IO.File]::Exists($ReleaseNotes)) {
    if ($PackageId -eq 'gloof') {
        throw "Release notes not found: '$ReleaseNotes'. Write them first (packaging/release-notes/README.md)."
    }
    $ReleaseNotes = ''
}

# Apps & Features display name and shortcut name. A disposable identity must never look like the
# public product next to a real install.
$packTitle = if ($PackageId -eq 'gloof') { 'gloof' } else { "gloof probe ($PackageId)" }
# The public product starts at logon (decision of 2026-10-05): a shell left out of a
# session would leave the taskbar auto-hidden until its next launch. Probes never autostart.
$shortcutLocations = if ($PackageId -eq 'gloof') { @('Desktop', 'StartMenuRoot', 'Startup') } else { @('Desktop', 'StartMenuRoot') }
# Setup welcome image: gloof wordmark on the night background, progress bar in the
# primary orchid (design system, primary-500). Source: packaging/splash-source.html. A channel with
# an image of its own names itself under the wordmark (splash-beta.png); any other channel, stable
# first, takes splash.png, which names none.
$splashImage = Join-Path $repoRoot "packaging\splash-$Channel.png"
if (-not [IO.File]::Exists($splashImage)) {
    $splashImage = Join-Path $repoRoot 'packaging\splash.png'
}
$splashProgressColor = '#b853ca'
if (-not [IO.File]::Exists($splashImage)) {
    throw "Setup splash image not found: '$splashImage'."
}
if ($AzureTrustedSignFile -and -not [IO.File]::Exists($AzureTrustedSignFile)) {
    throw "Azure Artifact Signing metadata not found: '$AzureTrustedSignFile'."
}

# A binary built with the dynamic C runtime names its DLLs in its import table, in ASCII: such a
# binary (a -SkipBuild over an older build, a crate that escaped the flag) would need the Visual C++
# Redistributable the setup no longer installs.
function Assert-StaticCrt([string]$Path) {
    $text = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($Path))
    foreach ($dll in @('VCRUNTIME140.dll', 'VCRUNTIME140_1.dll', 'MSVCP140.dll')) {
        if ($text.IndexOf($dll, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
            throw "'$Path' imports ${dll}: rebuild it with the static C runtime (without -SkipBuild)."
        }
    }
}

Push-Location $repoRoot
$stagingRoot = $null
try {
    . (Join-Path $repoRoot 'scripts\promotion-common.ps1')
    . (Join-Path $repoRoot 'scripts\package-signer.ps1')
    $dotnetVersion = (& dotnet --version).Trim()
    if ($LASTEXITCODE -ne 0 -or $dotnetVersion -ne $expectedDotnetVersion) {
        throw "Expected .NET SDK $expectedDotnetVersion from global.json, got '$dotnetVersion'."
    }

    $vpkHelp = (& vpk --help | Out-String)
    if ($LASTEXITCODE -ne 0 -or $vpkHelp -notmatch "Velopack CLI $([regex]::Escape($expectedVpkVersion))") {
        throw "Expected the global vpk CLI $expectedVpkVersion. Run: dotnet tool update -g vpk --version $expectedVpkVersion"
    }

    # Supply chain: a public release is not built over a known advisory. The weekly CI scan
    # went red for three weeks without anyone seeing it, so the check lives where a
    # release is made. Both workspaces, against the advisory database of the day (cargo-audit
    # fetches it), with the waivers of deny.toml and .cargo/audit.toml.
    # Before the build: a refusal costs seconds, not a release build. Probes ship nowhere and skip it.
    if ($PackageId -eq 'gloof') {
        $auditVersion = (& cargo audit --version 2>$null | Out-String)
        if ($LASTEXITCODE -ne 0 -or $auditVersion -notmatch [regex]::Escape($expectedCargoAuditVersion)) {
            throw "Expected cargo-audit $expectedCargoAuditVersion. Run: cargo install --locked cargo-audit --version $expectedCargoAuditVersion"
        }
        $denyVersion = (& cargo deny --version 2>$null | Out-String)
        if ($LASTEXITCODE -ne 0 -or $denyVersion -notmatch [regex]::Escape($expectedCargoDenyVersion)) {
            throw "Expected cargo-deny $expectedCargoDenyVersion. Run: cargo install --locked cargo-deny --version $expectedCargoDenyVersion"
        }
        # cargo-deny reads the GPUI graph through its [patch] paths: the patched GPUI must exist. The
        # script keeps a folder already generated from the same inputs.
        Invoke-Checked python @('-X', 'utf8', (Join-Path $repoRoot 'scripts\gpui-vendor.py'))
        foreach ($workspace in @($repoRoot, (Join-Path $repoRoot 'crates\loof-gpui-host'))) {
            Push-Location $workspace
            try {
                # The product workspace only: the GPUI lock also holds the crates GPUI pulls for
                # Linux, which never ship. cargo-deny leaves them out and reads the same advisories.
                if ($workspace -eq $repoRoot) {
                    Invoke-Checked cargo @('audit', '--deny', 'warnings')
                }
                Invoke-Checked cargo @('deny', '--locked', 'check', 'advisories', 'licenses', 'bans', 'sources')
            }
            finally { Pop-Location }
        }
        # Third-party licences: THIRD-PARTY-NOTICES.md and the list Settings shows are those
        # of this lock. A stale list, or a crate without a known licence, refuses the release.
        $aboutVersion = (& cargo about --version 2>$null | Out-String)
        if ($LASTEXITCODE -ne 0 -or $aboutVersion -notmatch [regex]::Escape($expectedCargoAboutVersion)) {
            throw "Expected cargo-about $expectedCargoAboutVersion. Run: cargo install --locked cargo-about --version $expectedCargoAboutVersion --features cli"
        }
        Invoke-Checked node @((Join-Path $repoRoot 'scripts\licenses.mjs'), '--check')
    }

    Invoke-Checked dotnet @('restore', 'packaging/runtime-dependencies.csproj', '--locked-mode')
    if (-not $SkipBuild) {
        # The C runtime is linked statically: the five executables import no VCRUNTIME140.dll,
        # so the setup has no Visual C++ prerequisite to download, nor to have refused. Through the
        # target's own variable, which a RUSTFLAGS of the session would silently override.
        if ($env:RUSTFLAGS -or $env:CARGO_ENCODED_RUSTFLAGS) {
            throw 'RUSTFLAGS is set in this session: a release is built with the static C runtime only.'
        }
        # The shipped Themes carry the release that shipped their values. The stamps of
        # this version are committed before the release is packaged, so that it is built from a
        # clean tree: nothing is written here, a missing stamp stops the package and names the
        # command. Probes ship nowhere and are not checked.
        if ($PackageId -eq 'gloof') {
            Invoke-Checked python @('-X', 'utf8', (Join-Path $repoRoot 'scripts\shipped-theme-stamps.py'), '--version', $Version, '--check')
        }
        $previousTargetRustflags = $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS
        $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = $staticCrtRustflags
        try {
            # The core records which commit this release is, for Settings (Advanced > About), like
            # dev-run.ps1: "RELEASE <commit>[+dirty] @ package".
            $buildCommit = (& git rev-parse --short=8 HEAD 2>$null)
            if (-not $buildCommit) { $buildCommit = 'unknown' }
            $buildDirty = if (& git status --porcelain --untracked-files=no 2>$null) { '+dirty' } else { '' }
            # The build day too (crates/loof-core/build.rs): a changed value rebuilds the core, so the
            # release is dated the day it is built. Both variables get back their previous values (a
            # session where dev-run.ps1 set them).
            $previousProvenance = $env:LOOF_BUILD_PROVENANCE
            $previousBuildDate = $env:LOOF_BUILD_DATE
            $env:LOOF_BUILD_PROVENANCE = "RELEASE $buildCommit$buildDirty @ package"
            $env:LOOF_BUILD_DATE = [DateTime]::UtcNow.ToString('yyyy-MM-dd')
            try { Invoke-Checked cargo @('build', '--release', '--locked') }
            finally {
                $env:LOOF_BUILD_PROVENANCE = $previousProvenance
                $env:LOOF_BUILD_DATE = $previousBuildDate
            }
            # GPUI shell host and GPUI Settings: their own workspace on the sealed patched GPUI,
# like dev-run.ps1.
            Invoke-Checked python @('-X', 'utf8', (Join-Path $repoRoot 'scripts\gpui-vendor.py'))
            Push-Location (Join-Path $repoRoot 'crates\loof-gpui-host')
            try { Invoke-Checked cargo @('build', '--release', '--locked', '-p', 'loof-gpui-host', '-p', 'loof-settings') }
            finally { Pop-Location }
        }
        finally { $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = $previousTargetRustflags }
    }

    . (Join-Path $repoRoot 'scripts\cargo-product.ps1')
    $dependencyMap = Get-CargoProductDependencyMap 'release'
    $actualNames = @($dependencyMap.Keys | ForEach-Object { [IO.Path]::GetFileName($_) } | Sort-Object)
    $expectedNames = @($expectedProductBinaries | Sort-Object)
    if (($actualNames -join '|') -ne ($expectedNames -join '|')) {
        throw "Product graph mismatch. Expected '$($expectedNames -join ', ')'; got '$($actualNames -join ', ')'."
    }

    # The GPUI host and GPUI Settings share the product target directory ('crates\loof-gpui-host\.cargo\config.toml').
    $releaseDirectory = Split-Path -Parent (@($dependencyMap.Keys)[0])
    $gpuiBinaries = @(
        [pscustomobject]@{
            Path = Join-Path $releaseDirectory 'gloof-gpui-host.exe'
            Label = 'GPUI host'
            Crates = @('crates\loof-gpui-host', 'crates\loof-ipc', 'crates\loof-style', 'crates\loof-shell-native', 'crates\loof-profile', 'crates\loof-monitor')
        },
        [pscustomobject]@{
            Path = Join-Path $releaseDirectory 'gloof-settings.exe'
            Label = 'GPUI Settings'
            Crates = @('crates\loof-settings', 'crates\loof-gpui-kit', 'crates\loof-settings-model', 'crates\loof-registry', 'crates\loof-ipc', 'crates\loof-profile')
        }
    )
    foreach ($gpuiBinary in $gpuiBinaries) {
        if (-not [IO.File]::Exists($gpuiBinary.Path)) {
            throw "$($gpuiBinary.Label) release binary not found: '$($gpuiBinary.Path)'."
        }
        $newestSource = Get-ChildItem ($gpuiBinary.Crates | ForEach-Object { Join-Path $repoRoot $_ }) -Recurse -Include *.rs, Cargo.toml |
            Sort-Object LastWriteTime -Descending | Select-Object -First 1
        if ($null -ne $newestSource -and (Get-Item $gpuiBinary.Path).LastWriteTime -lt $newestSource.LastWriteTime) {
            throw "Stale $($gpuiBinary.Label) binary: '$($gpuiBinary.Path)' is older than '$($newestSource.FullName)'."
        }
    }

    $runtimeLock = Get-Content -Raw (Join-Path $repoRoot 'packaging\packages.lock.json') | ConvertFrom-Json
    $runtimeDependencies = $runtimeLock.dependencies.'net8.0'
    $foundationVersion = $runtimeDependencies.'Microsoft.WindowsAppSDK.Foundation'.resolved
    $runtimeVersion = $runtimeDependencies.'Microsoft.WindowsAppSDK.Runtime'.resolved
    if ($runtimeVersion -ne '2.4.0') {
        throw "Windows App SDK lock drift: expected runtime 2.4.0, got '$runtimeVersion'."
    }
    $nugetRoot = Get-GlobalPackagesDirectory
    $bootstrapDll = Join-Path $nugetRoot "microsoft.windowsappsdk.foundation\$foundationVersion\runtimes\win-x64\native\Microsoft.WindowsAppRuntime.Bootstrap.dll"
    if (-not [IO.File]::Exists($bootstrapDll)) {
        throw "Windows App Runtime bootstrap DLL not found after locked restore: '$bootstrapDll'."
    }
    # The credits name this Bootstrap and carry its licence: both follow the restored package.
    $declaredLicences = Get-Content -Raw -Encoding UTF8 (Join-Path $repoRoot 'licenses\declared.json') | ConvertFrom-Json
    $declaredBootstrap = @($declaredLicences.components | Where-Object { $_.name -eq 'Windows App Runtime Bootstrap' })
    if ($declaredBootstrap.Count -ne 1 -or $declaredBootstrap[0].version -ne $foundationVersion) {
        throw "licenses\declared.json credits the Windows App Runtime Bootstrap at another version than $foundationVersion."
    }
    $sdkLicence = Join-Path $nugetRoot "microsoft.windowsappsdk.foundation\$foundationVersion\license.txt"
    $creditedLicence = Join-Path $repoRoot 'licenses\texts\windows-app-sdk.txt'
    $normalizeLicence = { param($path) ([IO.File]::ReadAllText($path) -replace "`r`n", "`n").Trim() }
    if ((& $normalizeLicence $sdkLicence) -cne (& $normalizeLicence $creditedLicence)) {
        throw "licenses\texts\windows-app-sdk.txt differs from the license.txt of Windows App SDK Foundation $foundationVersion."
    }

    $stagingRoot = Join-Path ([IO.Path]::GetTempPath()) ('gloof-velopack-' + [guid]::NewGuid().ToString('N'))
    [IO.Directory]::CreateDirectory($stagingRoot) | Out-Null
    $records = @()
    foreach ($binary in (@($dependencyMap.Keys) + @($gpuiBinaries | ForEach-Object { $_.Path }) | Sort-Object)) {
        $destination = Join-Path $stagingRoot ([IO.Path]::GetFileName($binary))
        Assert-StaticCrt $binary
        Copy-Item -LiteralPath $binary -Destination $destination
        $records += [ordered]@{
            name = [IO.Path]::GetFileName($destination)
            length = (Get-Item -LiteralPath $destination).Length
            sha256 = (Get-FileSha256 $destination).ToLowerInvariant()
        }
    }
    foreach ($source in @($bootstrapDll, (Join-Path $repoRoot 'THIRD-PARTY-NOTICES.md'))) {
        $destination = Join-Path $stagingRoot ([IO.Path]::GetFileName($source))
        Copy-Item -LiteralPath $source -Destination $destination
        # vpk skips a file Windows already trusts, so the Bootstrap keeps Microsoft's signature or not
        # depending on the machine. The installed releases refuse a file their publisher did not
        # sign: without its signature, vpk always signs it.
        if ($AzureTrustedSignFile -and $source -eq $bootstrapDll) {
            Invoke-Checked (Get-SignTool) @('remove', '/q', '/s', $destination)
        }
        $records += [ordered]@{
            name = [IO.Path]::GetFileName($destination)
            length = (Get-Item -LiteralPath $destination).Length
            sha256 = (Get-FileSha256 $destination).ToLowerInvariant()
        }
    }

    [IO.Directory]::CreateDirectory($OutputDirectory) | Out-Null
    $arguments = @(
        'pack',
        '--packId', $PackageId,
        '--packVersion', $Version,
        '--packDir', $stagingRoot,
        '--mainExe', 'gloof-core.exe',
        '--outputDir', $OutputDirectory,
        '--channel', $Channel,
        '--runtime', 'win-x64',
        '--packTitle', $packTitle,
        '--packAuthors', 'gloof',
        '--icon', (Join-Path $repoRoot 'assets\branding\prod\gloof.ico'),
        '--splashImage', $splashImage,
        '--splashProgressColor', $splashProgressColor,
        '--shortcuts', ($shortcutLocations -join ','),
        '--delta', 'None',
        '--noPortable'
    )
    if ($AzureTrustedSignFile) {
        $arguments += @('--azureTrustedSignFile', [IO.Path]::GetFullPath($AzureTrustedSignFile))
    }
    if ($ReleaseNotes) {
        $arguments += @('--releaseNotes', $ReleaseNotes)
    }
    Invoke-Checked vpk $arguments

    # What the updater of the installed releases will require: one signer for every executable.
    if ($AzureTrustedSignFile) {
        Assert-PackageSigner (Join-Path $OutputDirectory "$PackageId-$Version-$Channel-full.nupkg") | Out-Null
    }

    # gloof.app serves a versioned setup next to the stable '<id>-<channel>-Setup.exe' alias that
    # always points to the latest build of that channel. The versioned name carries the
    # channel, as the package does: a promoted release has a setup per channel, under one
    # version.
    $setupAlias = "$PackageId-$Channel-Setup.exe"
    $versionedSetup = "$PackageId-$Version-$Channel-Setup.exe"
    Copy-Item -LiteralPath (Join-Path $OutputDirectory $setupAlias) -Destination (Join-Path $OutputDirectory $versionedSetup) -Force

    # Published artifacts, hashed for the download page and the tester's own check.
    $outputs = @()
    foreach ($name in @($setupAlias, $versionedSetup, "$PackageId-$Version-$Channel-full.nupkg")) {
        $path = Join-Path $OutputDirectory $name
        if (-not [IO.File]::Exists($path)) {
            throw "Expected Velopack output not found: '$path'."
        }
        $outputs += [ordered]@{
            name = $name
            length = (Get-Item -LiteralPath $path).Length
            sha256 = (Get-FileSha256 $path).ToLowerInvariant()
        }
    }

    $manifest = [ordered]@{
        schema_version = 1
        created_at_utc = [DateTime]::UtcNow.ToString('o')
        package_id = $PackageId
        package_version = $Version
        package_title = $packTitle
        channel = $Channel
        shortcuts = $shortcutLocations
        runtime = 'win-x64'
        prerequisites = @()
        c_runtime = 'static'
        rust_toolchain = (rustc --version)
        dotnet_sdk = $dotnetVersion
        vpk_cli = $expectedVpkVersion
        windows_app_sdk_runtime = $runtimeVersion
        windows_app_sdk_foundation = $foundationVersion
        azure_artifact_signing = [bool]$AzureTrustedSignFile
        release_notes = if ($ReleaseNotes) { [IO.Path]::GetFileName($ReleaseNotes) } else { $null }
        setup_splash = [ordered]@{
            name = [IO.Path]::GetFileName($splashImage)
            length = (Get-Item -LiteralPath $splashImage).Length
            sha256 = (Get-FileSha256 $splashImage).ToLowerInvariant()
            progress_color = $splashProgressColor
        }
        files = @($records | Sort-Object name)
        outputs = @($outputs)
    }
    $manifestPath = Join-Path $OutputDirectory "package-input-$Version.json"
    $manifest | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $manifestPath -Encoding UTF8
    Write-Host "Velopack release created in '$OutputDirectory'." -ForegroundColor Green
    Write-Host "Input manifest: '$manifestPath'." -ForegroundColor Green
}
finally {
    Pop-Location
    if ($null -ne $stagingRoot -and [IO.Directory]::Exists($stagingRoot)) {
        $tempRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\') + '\'
        $candidate = [IO.Path]::GetFullPath($stagingRoot)
        if (-not $candidate.StartsWith($tempRoot, [StringComparison]::OrdinalIgnoreCase)) {
            throw "Refusing to remove staging outside the temporary directory: '$candidate'."
        }
        Remove-Item -LiteralPath $candidate -Recurse -Force
    }
}
