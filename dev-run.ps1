# dev-run.ps1 -- (re)launches loof for testing, with an UP-TO-DATE UI.
#
# Encoding note: pure ASCII (no accents) -- Windows PowerShell 5.1 reads a BOM-less .ps1 as Windows-1252,
# not UTF-8, and non-ASCII characters break parsing there. So we stay in ASCII.
#
# Why this script: `cargo run -p loof-core` rebuilds ONLY the core. The shell (Bar, Dock, popups)
# lives in loof-gpui-host, a SEPARATE exe with its own workspace that the core launches as a child
# process -> without this rebuild, you run on the OLD host. Also, the exe is locked while
# an instance is running.
#
# This script: (1) stops the processes of THIS checkout, (2) rebuilds the product, (3) relaunches the core.
#
# Usage:
#   .\dev-run.ps1            # build + run DEBUG (fast compile, for iterating)
#   .\dev-run.ps1 -Release   # build + run RELEASE (real feel/perf)
#   .\dev-run.ps1 -Profile gpui            # exclusive isolated session (taskbar managed)
#   .\dev-run.ps1 -Profile gpui -Parallel  # candidate session next to the active shell
#   .\dev-run.ps1 -Follow                  # same, then follows the core's log in this terminal
#
# Settings: GPUI Settings is the only configuration app. It is built with the
# host (same GPUI workspace, same patched GPUI) and the core always launches it.
#
# Session: -Profile isolates data, mutex and diagnostics; -Parallel (profile required)
# removes every system effect. Both variables are set on every launch, never inherited from the
# terminal. Two cores of the same profile take over from each other through its mutex.

param(
    [switch]$Release,
    [string]$Profile,
    [switch]$Parallel,
    # Follows the log of the launched core in this terminal (Ctrl+C stops following, not the shell).
    [switch]$Follow
)
if ($Parallel -and -not $Profile) { throw '-Parallel requires a named -Profile.' }
if ($Profile -and $Profile -cnotmatch '^[a-z0-9](?:[a-z0-9-]{0,30}[a-z0-9])?$') {
    throw "Invalid -Profile '$Profile': 1-32 of a-z, 0-9 and '-', not at either end."
}
. (Join-Path $PSScriptRoot 'scripts\cargo-product.ps1')

# (1) Stops the processes launched from THIS checkout (frees the locked .exe files). Target = exact
#     path of the binaries in this target\, never a name: the installed shell, another worktree or
#     another build are left alone. List derived from cargo metadata (single source), plus the
#     GPUI host of its own workspace.
$profileDir = if ($Release) { 'release' } else { 'debug' }
$depsOf = Get-CargoProductDependencyMap $profileDir
$binDir = Split-Path -Parent @($depsOf.Keys)[0]
# The launch below and the GPUI host's own cargo configuration both use target\ of this checkout. A
# redirected target-dir would build one binary and launch another, older one.
$expectedBinDir = Join-Path $PSScriptRoot "target\$profileDir"
if ([System.IO.Path]::GetFullPath($binDir).TrimEnd('\') -ine [System.IO.Path]::GetFullPath($expectedBinDir).TrimEnd('\')) {
    Write-Host "Refusing to run: cargo builds into $binDir, but this script launches from $expectedBinDir." -ForegroundColor Red
    Write-Host 'Remove the target-dir redirection (.cargo\config.toml, CARGO_TARGET_DIR) for this checkout.' -ForegroundColor Yellow
    exit 1
}
$ownBinaries = @(@($depsOf.Keys) + (Join-Path $binDir 'gloof-gpui-host.exe') + (Join-Path $binDir 'gloof-settings.exe') |
    ForEach-Object { [System.IO.Path]::GetFullPath($_).ToLowerInvariant() })
$names = @($ownBinaries | ForEach-Object { [System.IO.Path]::GetFileNameWithoutExtension($_) })
Get-Process -Name $names -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -and ($ownBinaries -contains $_.Path.ToLowerInvariant()) } |
    Stop-Process -Force

# (2) Builds the PRODUCT default-members (core, helpers), then
#     the shell's GPUI host.
$revision = (& git rev-parse --short=8 HEAD 2>$null)
if (-not $revision) { $revision = 'unknown' }
$dirty = if (& git status --porcelain --untracked-files=no 2>$null) { '+dirty' } else { '' }
$worktreeId = Split-Path (Split-Path $PSScriptRoot -Parent) -Leaf
$testKind = if ($Release) { 'TEST-RELEASE' } else { 'DEV' }
$env:LOOF_BUILD_PROVENANCE = "$testKind $revision$dirty @ $worktreeId"
# The build day (crates/loof-core/build.rs): a new value rebuilds the core, dated today.
$env:LOOF_BUILD_DATE = [DateTime]::UtcNow.ToString('yyyy-MM-dd')
Write-Host "Build provenance: $env:LOOF_BUILD_PROVENANCE" -ForegroundColor Cyan

$flags = @()
if ($Release) { $flags += '--release' }
cargo build @flags
if ($LASTEXITCODE -ne 0) {
    Write-Host 'Build failed -- nothing was relaunched.' -ForegroundColor Red
    exit 1
}
# GPUI host: own workspace on the qualified base; patched GPUI regenerated if its inputs change.
& python -X utf8 (Join-Path $PSScriptRoot 'scripts\gpui-vendor.py')
if ($LASTEXITCODE -ne 0) {
    Write-Host 'Patched GPUI not generated -- nothing was relaunched.' -ForegroundColor Red
    exit 1
}
Push-Location (Join-Path $PSScriptRoot 'crates\loof-gpui-host')
try {
    cargo build --locked @flags
    # GPUI Settings: same workspace and same patched GPUI as the host, always built with it.
    if ($LASTEXITCODE -eq 0) { cargo build --locked -p loof-settings @flags }
} finally { Pop-Location }
if ($LASTEXITCODE -ne 0) {
    Write-Host 'GPUI host build failed -- nothing was relaunched.' -ForegroundColor Red
    exit 1
}

# (2b) STALE-artifact guard: the incremental state of target\ can get corrupted (seen on
#      2026-07-07: cargo re-linked an old binary -- a dock reserving space as it once did -- while
#      `cargo build` said "Finished"; probable cause: the re-link failed on an exe locked by a
#      running instance). Symptom: you think you are testing today's code, you launch a ghost.
#      Detection: after a successful build, a binary cannot be OLDER than the sources OF THE
#      CRATES IT DEPENDS ON (not the whole workspace: changing loof-settings legitimately does not
#      rebuild loof-core). The graph is derived from cargo metadata.
#      ($profileDir and $depsOf were already computed before the kill, we reuse them.)
foreach ($bin in $depsOf.Keys) {
    $newestSrc = (Get-ChildItem $depsOf[$bin] -Recurse -Include *.rs, Cargo.toml |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1).LastWriteTime
    if ((Get-Item $bin).LastWriteTime -lt $newestSrc) {
        Write-Host "STALE ARTIFACT: $bin is older than the sources of its crates -- corrupted cargo cache." -ForegroundColor Red
        Write-Host "Fix: run cargo clean, then rerun this script." -ForegroundColor Yellow
        exit 1
    }
}

# (3) Launches the fresh core (it spawns the fresh UI), DETACHED: no terminal window is kept open
#     for it and its logs go to a file (target\<profile>\dev-run.log), which -Follow tails. The
#     binaries have no console of their own, in debug as in release (owner's review of 5 Dec).
#     Session set explicitly: a variable left in the terminal never changes the target.
$env:LOOF_PROFILE = $Profile
$env:LOOF_CANDIDATE = if ($Parallel) { '1' } else { '' }
$exe = if ($Release) { '.\target\release\gloof-core.exe' } else { '.\target\debug\gloof-core.exe' }
$session = if ($Profile) { "profile $Profile" } else { 'default profile' }
if ($Parallel) { $session += ', candidate (no system effect)' }
Write-Host "Launching $exe ($session) ..." -ForegroundColor Green
if (-not $Profile) {
    # On the default profile, gloof.toml belongs to the installed release. A dev build's
    # core never migrates it on disk and Settings refuses to save it if it has an older schema:
    # -Profile <name> to edit a configuration of your own.
    Write-Host 'Default profile: gloof.toml is read-only if it has an older schema.' -ForegroundColor Yellow
}
$log = Join-Path $PSScriptRoot "target\$profileDir\dev-run.log"
$errLog = Join-Path $PSScriptRoot "target\$profileDir\dev-run.err.log"
try {
    $core = Start-Process -FilePath (Join-Path $PSScriptRoot $exe) -WorkingDirectory $PSScriptRoot -PassThru `
        -RedirectStandardOutput $log -RedirectStandardError $errLog
} finally {
    Remove-Item Env:LOOF_PROFILE, Env:LOOF_CANDIDATE -ErrorAction SilentlyContinue
}
Write-Host "Core started (pid $($core.Id)). Logs: $errLog (stderr), $log (stdout)." -ForegroundColor Green
if ($Follow) { Get-Content -Path $errLog -Wait -Tail 40 }
