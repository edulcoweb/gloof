Set-StrictMode -Version Latest

function Invoke-GitCommand {
    param(
        [Parameter(Mandatory = $true)][string]$RepoRoot,
        [Parameter(Mandatory = $true)][string[]]$Arguments,
        [switch]$AllowFailure
    )

    $previousErrorAction = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $output = & git -C $RepoRoot @Arguments 2>&1
        $exitCode = $LASTEXITCODE
    }
    finally { $ErrorActionPreference = $previousErrorAction }
    if ($exitCode -ne 0 -and -not $AllowFailure) {
        throw "git $($Arguments -join ' ') failed:`n$($output -join [Environment]::NewLine)"
    }

    return [pscustomobject]@{
        ExitCode = $exitCode
        Output = @($output | ForEach-Object { $_.ToString() })
    }
}

function Get-CanonicalPath {
    param([Parameter(Mandatory = $true)][string]$Path)

    return [IO.Path]::GetFullPath($Path).TrimEnd([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar)
}

function Assert-PathUnderRoot {
    param(
        [Parameter(Mandatory = $true)][string]$Path,
        [Parameter(Mandatory = $true)][string]$Root
    )

    $canonicalPath = Get-CanonicalPath $Path
    $canonicalRoot = Get-CanonicalPath $Root
    $prefix = $canonicalRoot + [IO.Path]::DirectorySeparatorChar
    if (-not $canonicalPath.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Refusing filesystem operation outside '$canonicalRoot': '$canonicalPath'."
    }
    return $canonicalPath
}

function Get-GitWorktrees {
    param([Parameter(Mandatory = $true)][string]$RepoRoot)

    $lines = (Invoke-GitCommand -RepoRoot $RepoRoot -Arguments @('worktree', 'list', '--porcelain')).Output
    $worktrees = @()
    $current = $null
    foreach ($line in @($lines) + '') {
        if ($line -eq '') {
            if ($null -ne $current) {
                $worktrees += [pscustomobject]$current
                $current = $null
            }
            continue
        }
        if ($line.StartsWith('worktree ')) {
            $current = [ordered]@{ Path = $line.Substring(9); Head = $null; Branch = $null; Detached = $false }
        }
        elseif ($line.StartsWith('HEAD ')) { $current.Head = $line.Substring(5) }
        elseif ($line.StartsWith('branch ')) { $current.Branch = $line.Substring(7) }
        elseif ($line -eq 'detached') { $current.Detached = $true }
    }
    return @($worktrees)
}

function Get-PromotionAssessment {
    param(
        [Parameter(Mandatory = $true)][string]$RepoRoot,
        [switch]$AllowDirtyWorktrees
    )

    $repoRootCanonical = Get-CanonicalPath $RepoRoot
    $topLevel = (Invoke-GitCommand -RepoRoot $repoRootCanonical -Arguments @('rev-parse', '--show-toplevel')).Output[0]
    if ((Get-CanonicalPath $topLevel) -ne $repoRootCanonical) {
        throw "Promotion must be run from the repository root '$topLevel'."
    }

    $branchResult = Invoke-GitCommand -RepoRoot $repoRootCanonical -Arguments @('symbolic-ref', '--quiet', '--short', 'HEAD') -AllowFailure
    if ($branchResult.ExitCode -ne 0 -or $branchResult.Output.Count -eq 0 -or $branchResult.Output[0] -ne 'main') {
        throw "Stable promotion is only allowed from branch 'main'. Use dev-run.ps1 for a feature or detached worktree."
    }

    $sourceStatus = (Invoke-GitCommand -RepoRoot $repoRootCanonical -Arguments @('status', '--porcelain=v1', '--untracked-files=all')).Output
    if ($sourceStatus.Count -gt 0) {
        throw "The main worktree is not clean. Commit or stash every change before promotion."
    }

    $commit = (Invoke-GitCommand -RepoRoot $repoRootCanonical -Arguments @('rev-parse', 'HEAD')).Output[0]
    $parentsLine = (Invoke-GitCommand -RepoRoot $repoRootCanonical -Arguments @('show', '-s', '--format=%P', 'HEAD')).Output[0]
    $parents = @($parentsLine -split ' ' | Where-Object { $_ })

    $originChecked = $false
    $originRef = Invoke-GitCommand -RepoRoot $repoRootCanonical -Arguments @('show-ref', '--verify', '--quiet', 'refs/remotes/origin/main') -AllowFailure
    if ($originRef.ExitCode -eq 0) {
        $originChecked = $true
        $containsOrigin = Invoke-GitCommand -RepoRoot $repoRootCanonical -Arguments @('merge-base', '--is-ancestor', 'origin/main', 'HEAD') -AllowFailure
        if ($containsOrigin.ExitCode -ne 0) {
            throw "Local main does not contain origin/main. Integrate the remote branch before promotion."
        }
    }

    $dirtyWorktrees = @()
    foreach ($worktree in Get-GitWorktrees -RepoRoot $repoRootCanonical) {
        if ((Get-CanonicalPath $worktree.Path) -eq $repoRootCanonical) { continue }
        $status = (Invoke-GitCommand -RepoRoot $worktree.Path -Arguments @('status', '--porcelain=v1', '--untracked-files=all')).Output
        if ($status.Count -gt 0) {
            $dirtyWorktrees += [pscustomobject]@{
                path = Get-CanonicalPath $worktree.Path
                head = $worktree.Head
                branch = $worktree.Branch
                detached = [bool]$worktree.Detached
                changes = @($status)
            }
        }
    }

    if ($dirtyWorktrees.Count -gt 0 -and -not $AllowDirtyWorktrees) {
        $paths = $dirtyWorktrees | ForEach-Object { " - $($_.path)" }
        throw "Dirty worktrees were found. Promotion is blocked to prevent forgotten work:`n$($paths -join [Environment]::NewLine)`nReview them or rerun with -AllowDirtyWorktrees; the exception will be recorded in the deployment manifest."
    }

    return [pscustomobject]@{
        RepoRoot = $repoRootCanonical
        Commit = $commit
        Parents = @($parents)
        OriginChecked = $originChecked
        DirtyWorktrees = @($dirtyWorktrees)
    }
}

function Install-StagedBinaries {
    param(
        [Parameter(Mandatory = $true)][string]$StagingDirectory,
        [Parameter(Mandatory = $true)][string]$StableDirectory,
        [Parameter(Mandatory = $true)][string]$BackupDirectory,
        [Parameter(Mandatory = $true)]$BinaryRecords
    )

    [IO.Directory]::CreateDirectory($StableDirectory) | Out-Null
    [IO.Directory]::CreateDirectory($BackupDirectory) | Out-Null
    $installed = New-Object System.Collections.Generic.List[object]
    try {
        foreach ($record in $BinaryRecords) {
            $source = Join-Path $StagingDirectory $record.name
            $destination = Join-Path $StableDirectory $record.name
            $backup = Join-Path $BackupDirectory $record.name
            $existed = [IO.File]::Exists($destination)
            if ($existed) { [IO.File]::Replace($source, $destination, $backup) }
            else { [IO.File]::Move($source, $destination) }
            $installed.Add([pscustomobject]@{ name = $record.name; existed = $existed })
        }
    }
    catch {
        $installError = $_
        for ($index = $installed.Count - 1; $index -ge 0; $index--) {
            $entry = $installed[$index]
            $destination = Join-Path $StableDirectory $entry.name
            $backup = Join-Path $BackupDirectory $entry.name
            if ($entry.existed -and [IO.File]::Exists($backup)) {
                if ([IO.File]::Exists($destination)) {
                    $discard = Join-Path $BackupDirectory ('.discard-' + [guid]::NewGuid().ToString('N'))
                    [IO.File]::Replace($backup, $destination, $discard)
                    [IO.File]::Delete($discard)
                }
                else { [IO.File]::Move($backup, $destination) }
            }
            elseif ([IO.File]::Exists($destination)) { [IO.File]::Delete($destination) }
        }
        throw "Binary swap failed and completed files were restored: $installError"
    }

    return $installed.ToArray()
}

function Restore-InstalledBinaries {
    param(
        [Parameter(Mandatory = $true)][string]$StableDirectory,
        [Parameter(Mandatory = $true)][string]$BackupDirectory,
        [Parameter(Mandatory = $true)]$InstalledEntries
    )

    for ($index = $InstalledEntries.Count - 1; $index -ge 0; $index--) {
        $entry = $InstalledEntries[$index]
        $destination = Join-Path $StableDirectory $entry.name
        $backup = Join-Path $BackupDirectory $entry.name
        if ($entry.existed -and [IO.File]::Exists($backup)) {
            if ([IO.File]::Exists($destination)) {
                $discard = Join-Path $BackupDirectory ('.discard-' + [guid]::NewGuid().ToString('N'))
                [IO.File]::Replace($backup, $destination, $discard)
                [IO.File]::Delete($discard)
            }
            else { [IO.File]::Move($backup, $destination) }
        }
        elseif ([IO.File]::Exists($destination)) { [IO.File]::Delete($destination) }
    }
}

function Get-FileSha256 {
    param([Parameter(Mandatory = $true)][string]$Path)

    $stream = [IO.File]::OpenRead($Path)
    try {
        $sha = [Security.Cryptography.SHA256]::Create()
        try { return ([BitConverter]::ToString($sha.ComputeHash($stream))).Replace('-', '').ToLowerInvariant() }
        finally { $sha.Dispose() }
    }
    finally { $stream.Dispose() }
}

function Write-AtomicJson {
    param(
        [Parameter(Mandatory = $true)]$Value,
        [Parameter(Mandatory = $true)][string]$Path
    )

    $directory = Split-Path -Parent $Path
    [IO.Directory]::CreateDirectory($directory) | Out-Null
    $temporaryPath = Join-Path $directory ('.' + [IO.Path]::GetFileName($Path) + '.' + [guid]::NewGuid().ToString('N') + '.tmp')
    [IO.File]::WriteAllText($temporaryPath, ($Value | ConvertTo-Json -Depth 12), (New-Object Text.UTF8Encoding($false)))
    try {
        if ([IO.File]::Exists($Path)) {
            $backupPath = Join-Path $directory ('.' + [IO.Path]::GetFileName($Path) + '.' + [guid]::NewGuid().ToString('N') + '.bak')
            [IO.File]::Replace($temporaryPath, $Path, $backupPath)
            [IO.File]::Delete($backupPath)
        }
        else { [IO.File]::Move($temporaryPath, $Path) }
    }
    finally {
        if ([IO.File]::Exists($temporaryPath)) { [IO.File]::Delete($temporaryPath) }
    }
}
