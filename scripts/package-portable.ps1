[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidateSet("x64", "arm64")]
    [string] $Architecture,
    [Parameter(Mandatory)]
    [string] $Binary,
    [Parameter(Mandatory)]
    [string] $Destination
)

$ErrorActionPreference = "Stop"
$source = (Resolve-Path -LiteralPath $Binary).Path
$binaryBytes = [IO.File]::ReadAllBytes($source)
$peOffset = [BitConverter]::ToInt32($binaryBytes, 0x3c)
$machine = [BitConverter]::ToUInt16($binaryBytes, $peOffset + 4)
$expected = if ($Architecture -eq "arm64") { 0xAA64 } else { 0x8664 }
if ([BitConverter]::ToUInt32($binaryBytes, $peOffset) -ne 0x4550 -or $machine -ne $expected) {
    throw "The binary is not a PE executable for $Architecture."
}
$destDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Destination)
$folder = Join-Path $destDir "Context Actions $Architecture"
if (Test-Path $folder) { Remove-Item -Recurse -Force $folder }
New-Item -ItemType Directory -Path $folder -Force | Out-Null
$exe = Join-Path $folder "Context Actions.exe"
Copy-Item -LiteralPath $source -Destination $exe -Force
foreach ($name in @("README.md", "LICENSE", "PRIVACY.md", "SECURITY.md", "THIRD_PARTY_NOTICES.txt")) {
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot "../$name") -Destination $folder -Force
}

Push-Location (Join-Path $PSScriptRoot "..")
try {
    $metadata = cargo metadata --locked --format-version 1 | ConvertFrom-Json
    if ($LASTEXITCODE) { throw "Cargo metadata failed." }
} finally {
    Pop-Location
}
$references = @{}
$components = foreach ($item in $metadata.packages) {
    $ref = "pkg:cargo/{0}@{1}" -f $item.name, $item.version
    $references[$item.id] = $ref
    $component = [ordered]@{ type = "library"; "bom-ref" = $ref; name = $item.name; version = $item.version; purl = $ref }
    if ($item.license) {
        $component.licenses = @(@{ expression = $item.license })
    }
    if ($item.id -eq $metadata.resolve.root) {
        $component.type = "application"
    }
    [pscustomobject] $component
}
$dependencies = foreach ($node in $metadata.resolve.nodes) {
    [ordered]@{ ref = $references[$node.id]; dependsOn = @($node.dependencies | ForEach-Object { $references[$_] }) }
}
$sbom = [ordered]@{
    bomFormat = "CycloneDX"
    specVersion = "1.5"
    version = 1
    metadata = @{ component = $components | Where-Object { $_.type -eq "application" } }
    components = @($components | Where-Object { $_.type -ne "application" })
    dependencies = @($dependencies)
}
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
$sbomJson = $sbom | ConvertTo-Json -Depth 8
[IO.File]::WriteAllText((Join-Path $folder "sbom.cdx.json"), $sbomJson, $utf8NoBom)
$binaryHash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()
"$binaryHash  Context Actions.exe" | Set-Content -LiteralPath (Join-Path $folder "SHA256SUMS.txt") -Encoding ascii
$zip = Join-Path $destDir "Context Actions $Architecture.zip"
Compress-Archive -LiteralPath $folder -DestinationPath $zip -Force
$zipHash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
"$zipHash  Context Actions $Architecture.zip" | Set-Content -LiteralPath "$zip.sha256" -Encoding ascii
