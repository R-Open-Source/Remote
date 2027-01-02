# Run from an x64 Visual Studio Developer PowerShell with an interactive desktop.
# Make the installer from the same ZIP that passed the extracted bridge check.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (-not [Environment]::Is64BitProcess -or [Environment]::OSVersion.Platform -ne 'Win32NT') {
    throw 'Use a 64-bit Windows Developer PowerShell session.'
}
foreach ($tool in @('dotnet', 'cargo', 'cmake', 'nasm', 'python')) {
    Get-Command $tool -ErrorAction Stop | Out-Null
}
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$dist = Join-Path $root 'dist'
$target = Join-Path $root 'target'
[IO.Directory]::CreateDirectory($dist) | Out-Null
$work = Join-Path $dist ('windows-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
$publish = Join-Path $work 'app'
$verify = Join-Path $work 'verify'
$archive = Join-Path $work 'Remote-Online-windows-x86_64.zip'
$output = Join-Path $dist 'Remote-Online-windows-x86_64.zip'

$priorRustFlags = $env:CARGO_ENCODED_RUSTFLAGS
Push-Location $root
try {
    $separator = [char]31
    $flags = @()
    if ($priorRustFlags) { $flags += $priorRustFlags }
    elseif ($env:RUSTFLAGS) { $flags += ($env:RUSTFLAGS -split ' +') }
    foreach ($folder in @($HOME, $env:CARGO_HOME, $env:TEMP, $root)) {
        if ($folder) { $flags += "--remap-path-prefix=$folder=/build" }
    }
    $env:CARGO_ENCODED_RUSTFLAGS = ($flags + '--remap-path-scope=all') -join $separator
    cargo build --locked --release -p remote-core --target x86_64-pc-windows-msvc --target-dir $target
    if ($LASTEXITCODE -ne 0) { throw 'Cargo could not build remote_core.dll.' }
    dotnet publish (Join-Path $PSScriptRoot 'Remote.csproj') -c Release -r win-x64 --self-contained true --artifacts-path (Join-Path $work 'dotnet') -o $publish -p:DebugSymbols=false -p:DebugType=None
    if ($LASTEXITCODE -ne 0) { throw 'dotnet publish failed.' }

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::CreateFromDirectory($publish, $archive)
    [IO.Compression.ZipFile]::ExtractToDirectory($archive, $verify)
    foreach ($file in @('Remote.exe','remote_core.dll','Microsoft.Web.WebView2.Core.dll')) {
        if (-not (Test-Path -LiteralPath (Join-Path $verify $file) -PathType Leaf)) {
            throw "The archive is missing $file."
        }
    }
    $start = New-Object System.Diagnostics.ProcessStartInfo
    $start.FileName = Join-Path $verify 'Remote.exe'
    $start.Arguments = '--smoke-test'
    $start.WorkingDirectory = $verify
    $start.UseShellExecute = $false
    $start.EnvironmentVariables['WEBVIEW2_USER_DATA_FOLDER'] = Join-Path $work 'test-profile'
    $test = [Diagnostics.Process]::Start($start)
    try {
        if (-not $test.WaitForExit(60000)) {
            $test.Kill()
            $test.WaitForExit()
            throw 'The WebView2 bridge test timed out.'
        }
        if ($test.ExitCode -ne 0) {
            throw "The extracted program failed its offline test ($($test.ExitCode)). Check the WebView2 runtime."
        }
    } finally {
        $test.Dispose()
    }
    $setupArgs = @()
    if ($env:GITHUB_ACTIONS -eq 'true' -and $env:RUNNER_ENVIRONMENT -eq 'github-hosted') {
        $setupArgs += '--test'
    }
    python -B apps/windows/installer.py --directory $work @setupArgs
    if ($LASTEXITCODE) { throw 'Windows installer validation failed.' }
    $installer = 'Remote-Online-windows-x86_64-Setup.exe'
    Move-Item -LiteralPath (Join-Path $work $installer) -Destination (Join-Path $dist $installer) -Force
    if ([IO.File]::Exists($output)) {
        [IO.File]::Replace($archive, $output, (Join-Path $work 'previous.zip'))
    } else {
        [IO.File]::Move($archive, $output)
    }
    $zipHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $output).Hash
    Write-Output "$zipHash  Remote-Online-windows-x86_64.zip"
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $priorRustFlags
    Pop-Location
    # The WebView2 browser can briefly retain files after its parent has exited.
    for ($attempt = 1; $attempt -le 10; $attempt++) {
        try { Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction Stop; break }
        catch {
            if ($attempt -eq 10) { Write-Warning "Temporary build folder still in use: $work" }
            else { Start-Sleep -Milliseconds 500 }
        }
    }
}
