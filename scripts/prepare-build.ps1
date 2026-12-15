# Dot-source before Cargo so dependency panic messages cannot embed a private home path.
$nivoBuildMappings = @($env:USERPROFILE, $env:USERPROFILE.Replace('\', '/')) | Select-Object -Unique
$nivoBuildFlags = @()
if ($env:CARGO_ENCODED_RUSTFLAGS) {
    $nivoBuildFlags += $env:CARGO_ENCODED_RUSTFLAGS.Split([char]31)
} elseif ($env:RUSTFLAGS) {
    throw 'Use CARGO_ENCODED_RUSTFLAGS instead of RUSTFLAGS when preparing a public build.'
}
foreach ($nivoBuildPath in $nivoBuildMappings) {
    $nivoBuildFlags += "--remap-path-prefix=$nivoBuildPath=/build"
}
$env:CARGO_ENCODED_RUSTFLAGS = $nivoBuildFlags -join [char]31
$nivoBuildSysroot = rustc --print sysroot
if ($LASTEXITCODE) { throw 'Rust sysroot lookup failed.' }
$env:LIBRARY_PATH = "$nivoBuildSysroot/lib/rustlib/x86_64-pc-windows-gnu/lib/self-contained"
