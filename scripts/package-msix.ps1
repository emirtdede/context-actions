[CmdletBinding()]
param(
    [ValidateSet("x64", "arm64")]
    [string] $Architecture = "x64",
    [string] $Binary = "target\release\context-actions.exe",
    [string] $Version = "1.0.0.0",
    [string] $Destination = "dist",
    [string] $PfxPath = "",
    [string] $PfxPassword = ""
)

$ErrorActionPreference = "Stop"
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$binPath = (Resolve-Path -LiteralPath (Join-Path $repoRoot $Binary)).Path
$msixSrc = Join-Path $repoRoot "packaging\msix"
$assetsSrc = Join-Path $msixSrc "Assets"
$manifestSrc = Join-Path $msixSrc "AppxManifest.xml"

if (-not (Test-Path $manifestSrc)) { throw "Missing $manifestSrc" }
if (-not (Test-Path $assetsSrc)) { throw "Missing $assetsSrc" }

$makeAppx = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin" -Recurse -Filter "makeappx.exe" -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -match "\\(x64|arm64)\\" } |
    Sort-Object FullName -Descending | Select-Object -First 1
if (-not $makeAppx) { throw "Windows SDK makeappx.exe not found." }

$makePri = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin" -Recurse -Filter "makepri.exe" -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -match "\\(x64|arm64)\\" } |
    Sort-Object FullName -Descending | Select-Object -First 1

$destDir = Join-Path $repoRoot $Destination
New-Item -ItemType Directory -Path $destDir -Force | Out-Null
$stageDir = Join-Path $destDir "msix-stage-$Architecture"
if (Test-Path $stageDir) { Remove-Item -Recurse -Force $stageDir }
New-Item -ItemType Directory -Path (Join-Path $stageDir "Assets") -Force | Out-Null

# Stage binary, docs, manifest (with target architecture & version), and PNG tile assets
Copy-Item -LiteralPath $binPath -Destination (Join-Path $stageDir "Context Actions.exe") -Force
foreach ($doc in @("README.md", "LICENSE", "PRIVACY.md", "THIRD_PARTY_NOTICES.txt")) {
    $p = Join-Path $repoRoot $doc
    if (Test-Path $p) { Copy-Item -LiteralPath $p -Destination $stageDir -Force }
}
Copy-Item -Path (Join-Path $assetsSrc "*.png") -Destination (Join-Path $stageDir "Assets") -Force

$manifestText = Get-Content -Raw -Encoding UTF8 $manifestSrc
$manifestText = $manifestText -creplace 'ProcessorArchitecture="[^"]+"', "ProcessorArchitecture=`"$Architecture`""
$manifestText = $manifestText -creplace 'Version="[^"]+"', "Version=`"$Version`""
$stageManifest = Join-Path $stageDir "AppxManifest.xml"
[IO.File]::WriteAllText($stageManifest, $manifestText, (New-Object System.Text.UTF8Encoding($false)))

# Build PRI index so MRT scale/targetsize/unplated/lightunplated icons resolve cleanly in Windows 11
if ($makePri) {
    $priCfg = Join-Path $destDir "priconfig-$Architecture.xml"
    & $makePri.FullName createconfig /cf $priCfg /dq en-US /o | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "makepri createconfig failed." }
    & $makePri.FullName new /pr $stageDir /cf $priCfg /mn $stageManifest /of (Join-Path $stageDir "resources.pri") /o | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "makepri new failed." }
    Remove-Item -LiteralPath $priCfg -Force -ErrorAction SilentlyContinue
}

$msixPath = Join-Path $destDir "ContextActions_${Version}_${Architecture}.msix"
if (Test-Path $msixPath) { Remove-Item -LiteralPath $msixPath -Force }
& $makeAppx.FullName pack /d $stageDir /p $msixPath /o
if ($LASTEXITCODE -ne 0) { throw "makeappx pack failed." }

if ($PfxPath -and (Test-Path $PfxPath)) {
    $signTool = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin" -Recurse -Filter "signtool.exe" -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match "\\x64\\" } |
        Sort-Object FullName -Descending | Select-Object -First 1
    if (-not $signTool) { throw "signtool.exe not found for optional local signing." }
    $signArgs = @("sign", "/fd", "SHA256", "/a", "/f", $PfxPath)
    if ($PfxPassword) { $signArgs += @("/p", $PfxPassword) }
    $signArgs += $msixPath
    & $signTool.FullName @signArgs
    if ($LASTEXITCODE -ne 0) { throw "signtool failed." }
}

$hash = (Get-FileHash -LiteralPath $msixPath -Algorithm SHA256).Hash.ToLowerInvariant()
$leaf = Split-Path -Leaf $msixPath
"$hash  $leaf" | Set-Content -LiteralPath "$msixPath.sha256" -Encoding ascii
Write-Output "MSIX_PACKED=$msixPath"
Write-Output "MSIX_SHA256=$hash"
