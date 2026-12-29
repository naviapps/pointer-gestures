# A native Windows acceptance gate. Live probes require an isolated, owned desktop.
param(
    [switch]$Distribution,
    [switch]$OwnedDesktop,
    [string]$SourceCommit = $env:POINTER_GESTURES_SOURCE_COMMIT,
    [string]$SourceFingerprint = $env:POINTER_GESTURES_SOURCE_FINGERPRINT,
    [string]$ArtifactsDirectory
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$target = 'x86_64-pc-windows-msvc'
$hostArchitecture = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture
if (-not $IsWindows -or $hostArchitecture -notin @('X64', 'Arm64') -or
    [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne $hostArchitecture) {
    throw 'Run in native 64-bit Windows PowerShell.'
}
if ($OwnedDesktop -and ($env:GITHUB_ACTIONS -eq 'true')) {
    throw 'Desktop probes are restricted to owned, isolated desktops.'
}
# Check each path component, including selected roots and output ancestors.
function Assert-OrdinaryPath($Path, [switch]$Directory, [switch]$AllowMissing) {
    $full = [IO.Path]::GetFullPath($Path)
    for ($current = $full; $current; $current = [IO.Path]::GetDirectoryName($current)) {
        try { $item = Get-Item -LiteralPath $current -Force -ErrorAction Stop }
        catch [System.Management.Automation.ItemNotFoundException] {
            if ($AllowMissing) { continue }
            throw
        }
        if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            (($Directory -or $current -ne $full) -and -not $item.PSIsContainer) -or
            (-not $Directory -and $current -eq $full -and $item.PSIsContainer)) {
            throw "Acceptance requires ordinary paths: $current"
        }
    }
}

Assert-OrdinaryPath $root -Directory
$msvcHost = if ($hostArchitecture -eq 'Arm64') { 'arm64' } else { 'x64' }
if ($env:VSCMD_ARG_HOST_ARCH -ne $msvcHost -or $env:VSCMD_ARG_TGT_ARCH -ne 'x64' -or
    -not $env:VCToolsInstallDir) {
    throw "Select the Visual Studio $msvcHost-hosted x64 developer environment."
}
$linker = (Get-Command link.exe -CommandType Application).Source
$expected = Join-Path $env:VCToolsInstallDir "bin/Host$msvcHost/x64/link.exe"
if ($linker -ne (Resolve-Path -LiteralPath $expected).Path) {
    throw "The selected linker must be the $msvcHost-hosted x64 MSVC linker."
}
$env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER = $linker

function Invoke-Cargo {
    & rustup run $toolchain cargo @args
    if ($LASTEXITCODE -ne 0) { throw "Cargo $($args[0]) failed ($LASTEXITCODE)." }
}

function Get-CleanRevision($Inputs) {
    foreach ($name in @('GIT_DIR', 'GIT_WORK_TREE', 'GIT_INDEX_FILE', 'GIT_COMMON_DIR', 'GIT_OBJECT_DIRECTORY', 'GIT_ALTERNATE_OBJECT_DIRECTORIES')) {
        if ([Environment]::GetEnvironmentVariable($name)) { throw "Acceptance requires the checkout's own Git metadata: $name" }
    }
    $checkout = & git rev-parse --show-toplevel
    if ($LASTEXITCODE -ne 0 -or [IO.Path]::GetFullPath($checkout) -ne $root) {
        throw 'The Git checkout must be the SDK root.'
    }
    $revision = & git rev-parse --verify HEAD
    if ($LASTEXITCODE -ne 0 -or $revision -cnotmatch '^[a-f0-9]{40}$') {
        throw 'A full source revision is required.'
    }
    $index = & git ls-files -v
    if ($LASTEXITCODE -ne 0 -or ($index -cmatch '^[a-zS] ')) {
        throw 'Acceptance requires an index without assume-unchanged or skip-worktree entries.'
    }
    & git diff --cached --no-ext-diff --quiet HEAD --
    if ($LASTEXITCODE -ne 0) { throw 'The Git index differs from HEAD.' }
    $changes = & git -c core.fsmonitor=false -c core.ignorestat=false -c core.untrackedcache=false status --porcelain=v1 --untracked-files=all
    if ($LASTEXITCODE -ne 0 -or $changes) {
        throw 'Use a clean committed SDK checkout for acceptance.'
    }

    # A status check can trust stale stat data. Compare the actual bytes of all
    # tracked files to their staged blob IDs, without project filters.
    $entries = & git -c core.quotePath=false ls-files --stage
    if ($LASTEXITCODE -ne 0 -or -not $entries) { throw 'Cannot read the Git index.' }
    $paths = @()
    $blobs = @()
    foreach ($entry in $entries) {
        if ($entry -cnotmatch '^100(?:644|755) ([a-f0-9]{40}) 0\t([^"\r\n\t]+)$') {
            throw 'Acceptance requires ordinary tracked files in the index.'
        }
        $blobs += $Matches[1]
        $paths += $Matches[2]
        Assert-OrdinaryPath (Join-Path $root $Matches[2])
    }
    $actual = @($paths | git hash-object --no-filters --stdin-paths)
    if ($LASTEXITCODE -ne 0 -or ($actual -join "`n") -cne ($blobs -join "`n")) {
        throw 'The worktree bytes differ from the Git index.'
    }
    foreach ($path in $Inputs.Keys) {
        if ($paths -cnotcontains $path) { throw "Acceptance source is untracked: $path" }
    }
    return $revision
}

function Get-TreeFiles($Path) {
    Assert-OrdinaryPath $Path -Directory
    foreach ($item in Get-ChildItem -LiteralPath $Path -Force) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "Acceptance source inputs must use ordinary paths: $($item.FullName)"
        }
        if ($item.PSIsContainer) {
            if ($item.Name -ne 'target') { Get-TreeFiles $item.FullName }
        } else { $item }
    }
}

function Get-SourceInputs {
    $files = foreach ($path in @('Cargo.toml', 'Cargo.lock', 'rust-toolchain.toml', 'mise.toml', 'README.md', 'LICENSE')) {
        Assert-OrdinaryPath (Join-Path $root $path)
        Get-Item -LiteralPath $path -Force
    }
    foreach ($path in @('crates', 'bindings/web/rust', 'fixtures/consumers/rust', 'distribution/web-package', 'scripts', 'legal')) {
        $files += Get-TreeFiles (Join-Path $root $path)
    }
    if (Test-Path -LiteralPath '.cargo') { $files += Get-TreeFiles (Join-Path $root '.cargo') }
    $inputs = [ordered]@{}
    foreach ($file in ($files | Sort-Object FullName)) {
        Assert-OrdinaryPath $file.FullName
        $name = [IO.Path]::GetRelativePath($root, $file.FullName).Replace('\', '/')
        $inputs[$name] = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    }
    return $inputs
}

function Get-InputFingerprint($Inputs) {
    $bytes = [Text.Encoding]::UTF8.GetBytes(($Inputs | ConvertTo-Json -Compress))
    return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
}

function Assert-X64Executable($Path) {
    Assert-OrdinaryPath $Path
    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($Path))
    try {
        if ($reader.ReadUInt16() -ne 0x5a4d) { throw 'Expected an executable DOS header.' }
        $reader.BaseStream.Position = 0x3c
        $reader.BaseStream.Position = $reader.ReadUInt32()
        if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664) {
            throw 'Expected an x64 PE executable.'
        }
    } finally { $reader.Dispose() }
}

Push-Location $root
$env:GIT_NO_REPLACE_OBJECTS = '1'
$env:GIT_NO_LAZY_FETCH = '1'
try {
    $captured = $SourceCommit -or $SourceFingerprint
    $inputs = Get-SourceInputs
    $inputFingerprint = Get-InputFingerprint $inputs
    if ($captured) {
        if ($env:GITHUB_ACTIONS -eq 'true' -or $SourceCommit -cnotmatch '^[a-f0-9]{40}$' -or
            $SourceFingerprint -cnotmatch '^[a-f0-9]{64}$') {
            throw 'Captured source requires a full commit and workspace SHA-256 on an owned worker.'
        }
        if ($Distribution -or (Test-Path -LiteralPath '.git')) {
            throw 'Captured-source mode requires an extracted source tree. Distribution requires clean Git.'
        }
    } else {
        $SourceCommit = Get-CleanRevision $inputs
    }
    if ($env:GITHUB_SHA -and $env:GITHUB_SHA -ne $SourceCommit) {
        throw 'Source differs from the Actions revision.'
    }
    $rustPin = [regex]::Match((Get-Content -LiteralPath rust-toolchain.toml -Raw), '(?m)^channel = "([^"]+)"$').Groups[1].Value
    $rustHost = if ($hostArchitecture -eq 'Arm64') { 'aarch64-pc-windows-msvc' } else { $target }
    if ($rustPin -cnotmatch '^\d+\.\d+\.\d+$') { throw 'Expected an exact Rust toolchain release.' }
    $env:RUSTUP_AUTO_INSTALL = '0'
    $toolchain = "$rustPin-$rustHost"
    $rustInfo = & rustup run $toolchain rustc -vV
    if ($LASTEXITCODE -ne 0 -or -not $rustPin -or
        $rustInfo -cnotcontains "release: $rustPin" -or $rustInfo -cnotcontains "host: $rustHost") {
        throw 'Use the pinned native Rust toolchain.'
    }
    $rustVersion = $rustInfo[0]
    $env:RUSTC = & rustup which --toolchain $toolchain rustc
    if ($LASTEXITCODE -ne 0) { throw 'Cannot locate the pinned native Rust compiler.' }
    Remove-Item Env:RUSTC_WRAPPER, Env:RUSTC_WORKSPACE_WRAPPER -ErrorAction SilentlyContinue
    if (-not $ArtifactsDirectory) {
        $ArtifactsDirectory = if ($env:RUNNER_TEMP) { Join-Path $env:RUNNER_TEMP 'sdk-acceptance' } else { Join-Path $root '.native-build' }
    }
    if (-not [IO.Path]::IsPathFullyQualified($ArtifactsDirectory)) { throw 'Use an absolute evidence directory.' }
    $artifactBase = [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetFullPath($ArtifactsDirectory))
    $localEvidence = Join-Path $root '.native-build'
    if (($artifactBase -eq $root -or $artifactBase.StartsWith("$root\", [StringComparison]::OrdinalIgnoreCase)) -and
        $artifactBase -ne $localEvidence -and -not $artifactBase.StartsWith("$localEvidence\", [StringComparison]::OrdinalIgnoreCase)) {
        throw 'Keep evidence outside SDK source inputs, or use the ignored .native-build directory.'
    }
    Assert-OrdinaryPath $artifactBase -Directory -AllowMissing
    $output = Join-Path $artifactBase "pointer-gestures-windows-$([guid]::NewGuid())"
    Assert-OrdinaryPath ([IO.Path]::GetTempPath()) -Directory
    $build = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) "pointer-gestures-x64-$([guid]::NewGuid())")
    $env:CARGO_TARGET_DIR = $build.FullName
    $env:RUSTUP_AUTO_INSTALL = '0'
    Remove-Item Env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER -ErrorAction SilentlyContinue
    try {
        Invoke-Cargo fetch --locked --target $target
        Invoke-Cargo clippy --workspace --all-targets --locked --offline --target $target '--' -D warnings
        Invoke-Cargo test --quiet --workspace --locked --offline --target $target
        $consumer = 'fixtures/consumers/rust/Cargo.toml'
        Invoke-Cargo fetch --manifest-path $consumer --locked --target $target
        $graph = Invoke-Cargo tree --manifest-path $consumer --package pointer-gestures-windows-consumer --locked --offline --target $target --edges normal --prefix none --format '{p}|{f}'
        $actual = @($graph | ForEach-Object { ($_ -split ' ')[0] } |
            Where-Object { $_ -cmatch '^pointer-gesture-' -or $_ -cin @('tiny-skia', 'objc2', 'windows-sys') } | Sort-Object -Unique)
        $expected = @('pointer-gesture-recognition', 'pointer-gesture-recognition-windows', 'pointer-gesture-rendering',
            'pointer-gesture-rendering-windows', 'tiny-skia', 'windows-sys') | Sort-Object
        if (($actual -join ' ') -cne ($expected -join ' ') -or
            -not ($graph -cmatch '^pointer-gesture-rendering v[^|]+\|(?:[^,]+,)*raster(?:,|$)')) {
            throw 'The Windows consumer dependency graph differs from its native recognition and raster rendering boundary.'
        }
        Invoke-Cargo build --manifest-path $consumer --package pointer-gestures-windows-consumer --locked --offline --target $target
        $consumerExe = Join-Path $build.FullName "$target/debug/pointer-gestures-windows-consumer.exe"
        Assert-X64Executable $consumerExe
        & $consumerExe
        if ($LASTEXITCODE -ne 0) { throw 'Independent Windows consumer failed.' }

        if ($Distribution) {
            Invoke-Cargo package --workspace --exclude pointer-gestures-wasm --all-features --locked --target $target
            $verifier = 'distribution/web-package/Cargo.toml'
            Invoke-Cargo fetch --manifest-path $verifier --locked --target $target
            Invoke-Cargo test --manifest-path $verifier --locked --offline --target $target
        }
        $probes = [ordered]@{}
        # Link the exact release probes in headless mode too. Only the explicit
        # desktop opt-in permits global hooks, SendInput and overlay windows.
        Invoke-Cargo build --locked --offline --release --target $target --package pointer-gesture-recognition-windows --package pointer-gesture-rendering-windows --example desktop_probe --example desktop_overlay_probe
        foreach ($name in @('desktop_probe', 'desktop_overlay_probe')) {
            $exe = Join-Path $build.FullName "$target/release/examples/$name.exe"
            Assert-X64Executable $exe
            if ($OwnedDesktop) {
                if ($name -eq 'desktop_probe') { & $exe } else { & $exe --owned-desktop }
                if ($LASTEXITCODE -ne 0) { throw "$name failed." }
            }
            $probes["$name.exe"] = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()
        }
        $finalInputs = Get-SourceInputs
        if ((-not $captured -and (Get-CleanRevision $finalInputs) -ne $SourceCommit) -or
            ((Get-InputFingerprint $finalInputs) -cne $inputFingerprint)) {
            throw 'SDK source inputs changed during Windows acceptance.'
        }
        Assert-OrdinaryPath $artifactBase -Directory -AllowMissing
        New-Item -ItemType Directory -Path $output | Out-Null
        Assert-OrdinaryPath $output -Directory
        foreach ($name in $probes.Keys) {
            Copy-Item -LiteralPath (Join-Path $build.FullName "$target/release/examples/$name") -Destination $output
            if ((Get-FileHash -LiteralPath (Join-Path $output $name) -Algorithm SHA256).Hash.ToLowerInvariant() -cne $probes[$name]) {
                throw 'Retained probe bytes differ from the linked executable.'
            }
        }
        [ordered]@{
            status = 'passed'
            sourceCommit = $SourceCommit
            suppliedSourceFingerprint = if ($captured) { $SourceFingerprint } else { $null }
            selectedInputsSha256 = $inputFingerprint
            sourceInputs = $inputs
            hostArchitecture = $hostArchitecture.ToString().ToLowerInvariant()
            osVersion = [Environment]::OSVersion.VersionString
            rustVersion = $rustVersion
            target = $target
            runId = $env:GITHUB_RUN_ID
            runAttempt = $env:GITHUB_RUN_ATTEMPT
            distribution = $Distribution.IsPresent
            linkedProbes = $probes
            desktopProbes = if ($OwnedDesktop) { $probes } else { [ordered]@{} }
        } | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $output 'pointer-gestures-windows.json') -Encoding utf8
        Write-Host "Windows x64 acceptance passed. Evidence: $output"
    } finally { Remove-Item -LiteralPath $build.FullName -Recurse -Force }
} finally { Pop-Location }
