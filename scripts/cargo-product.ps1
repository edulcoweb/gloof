# Shared Cargo metadata helpers for product build/deploy scripts.
# ASCII only: Windows PowerShell 5.1 reads BOM-less scripts with the active ANSI code page.

function Get-CargoProductDependencyMap([string]$ProfileDir) {
    $json = cargo metadata --format-version 1
    if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed.' }
    $metadata = $json | ConvertFrom-Json

    $packages = @{}
    foreach ($package in $metadata.packages) { $packages[$package.id] = $package }
    $nodes = @{}
    foreach ($node in $metadata.resolve.nodes) { $nodes[$node.id] = $node }
    $workspaceMembers = @{}
    foreach ($id in $metadata.workspace_members) { $workspaceMembers[$id] = $true }

    $result = @{}
    foreach ($rootId in $metadata.workspace_default_members) {
        $root = $packages[$rootId]
        foreach ($target in $root.targets) {
            if (-not ($target.kind -contains 'bin')) { continue }

            $sourceDirs = New-Object System.Collections.Generic.List[string]
            $seen = @{}
            $pending = New-Object System.Collections.Generic.Stack[string]
            $pending.Push($rootId)
            while ($pending.Count -gt 0) {
                $id = $pending.Pop()
                if ($seen.ContainsKey($id)) { continue }
                $seen[$id] = $true

                if ($workspaceMembers.ContainsKey($id)) {
                    $manifest = $packages[$id].manifest_path
                    $sourceDirs.Add((Split-Path -Parent $manifest))
                }
                foreach ($dependency in $nodes[$id].dependencies) {
                    if (-not $seen.ContainsKey($dependency)) { $pending.Push($dependency) }
                }
            }

            $binary = Join-Path (Join-Path $metadata.target_directory $ProfileDir) ($target.name + '.exe')
            $result[$binary] = @($sourceDirs | Sort-Object -Unique)
        }
    }
    if ($result.Count -eq 0) { throw 'No product binary found in workspace_default_members.' }
    return $result
}
