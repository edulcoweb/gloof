# package-signer.ps1 -- who signed the executables of a gloof package. Dot-sourced by package.ps1 and
# publish-update.ps1.
# ASCII only: Windows PowerShell 5.1 reads BOM-less scripts with the active ANSI code page.

# The signer of a package's core, as the updater names it; '' for an unsigned core. Throws when a
# signature is not valid, and when the core is signed but another executable is unsigned or signed by
# someone else: the updater would refuse the release and roll it back.
# -AllowRedistributed accepts Microsoft's signature on the Windows App Runtime Bootstrap, as the
# updater does from 0.2.0 on (REDISTRIBUTED in crates/loof-update/src/trust.rs).
function Assert-PackageSigner([string]$Package, [switch]$AllowRedistributed) {
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $root = Join-Path ([IO.Path]::GetTempPath()) ('gloof-signer-' + [guid]::NewGuid().ToString('N'))
    [IO.Directory]::CreateDirectory($root) | Out-Null
    try {
        $signers = @{}
        $archive = [IO.Compression.ZipFile]::OpenRead($Package)
        try {
            foreach ($entry in $archive.Entries) {
                if ($entry.FullName -notmatch '^lib/app/[^/]+\.(exe|dll)$') { continue }
                $file = Join-Path $root $entry.Name
                [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $file)
                $signature = Get-AuthenticodeSignature -LiteralPath $file
                if ($signature.Status -eq 'NotSigned') { $signers[$entry.Name] = '' }
                elseif ($signature.Status -eq 'Valid') {
                    $signers[$entry.Name] = $signature.SignerCertificate.GetNameInfo('SimpleName', $false)
                }
                else { throw "The signature of $($entry.Name) is not valid: $($signature.Status)." }
            }
        }
        finally { $archive.Dispose() }
        if (-not $signers.ContainsKey('gloof-core.exe')) { throw "$Package has no lib/app/gloof-core.exe." }
        $publisher = $signers['gloof-core.exe']
        if (-not $publisher) { return '' }
        foreach ($name in ($signers.Keys | Sort-Object)) {
            $signer = $signers[$name]
            if ($signer -eq $publisher) { continue }
            if ($AllowRedistributed -and $name -eq 'Microsoft.WindowsAppRuntime.Bootstrap.dll' -and
                $signer -eq 'Microsoft Corporation') { continue }
            $found = if ($signer) { "signed by '$signer'" } else { 'not signed' }
            throw "$name is $found, not by '$publisher': the installed releases would refuse this update."
        }
        return $publisher
    }
    finally { Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue }
}
