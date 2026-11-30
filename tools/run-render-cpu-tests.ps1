param(
    [string]$BindingsPath,
    [string]$TargetDirectory
)

$ErrorActionPreference = 'Stop'
$repositoryRoot = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
if (-not $TargetDirectory) {
    $TargetDirectory = Join-Path $repositoryRoot 'target'
}
if (-not $BindingsPath) {
    $buildDirectory = Join-Path $TargetDirectory 'debug\build'
    $bindingsFiles = Get-ChildItem -LiteralPath $buildDirectory -Directory -Filter 'diligent-sys-*' |
        ForEach-Object {
            $candidate = Join-Path $_.FullName 'out\bindings.rs'
            if (Test-Path -LiteralPath $candidate -PathType Leaf) {
                Get-Item -LiteralPath $candidate
            }
        }
    $latestBindings = $bindingsFiles | Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
    if (-not $latestBindings) {
        throw 'No generated Diligent bindings found. Run cargo check -p bevy_render first, or provide -BindingsPath.'
    }
    $BindingsPath = $latestBindings.FullName
}

$previousBindingsPath = [Environment]::GetEnvironmentVariable('DILIGENT_TEST_BINDINGS', 'Process')
try {
    $env:DILIGENT_TEST_BINDINGS = (Resolve-Path -LiteralPath $BindingsPath).Path
    $testSource = Join-Path $PSScriptRoot 'render_cpu_tests.rs'
    $testBinary = Join-Path $TargetDirectory 'render_cpu_tests.exe'
    & rustc --edition=2024 -A dead-code --test $testSource -o $testBinary
    if ($LASTEXITCODE -ne 0) {
        throw "CPU regression test compilation failed with exit code $LASTEXITCODE."
    }
    & $testBinary
    if ($LASTEXITCODE -ne 0) {
        throw "CPU regression tests failed with exit code $LASTEXITCODE."
    }
}
finally {
    [Environment]::SetEnvironmentVariable('DILIGENT_TEST_BINDINGS', $previousBindingsPath, 'Process')
}
