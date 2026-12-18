[CmdletBinding()]
param([switch]$Offline, [switch]$CheckCli, [switch]$Motion)
$ErrorActionPreference='Stop'
$PSNativeCommandUseErrorActionPreference=$false
Push-Location -LiteralPath $PSScriptRoot
try {
    $tools = Join-Path $env:USERPROFILE '.tools'
    if (!(Get-Command cargo -ErrorAction SilentlyContinue) -and (Test-Path -LiteralPath "$tools\nivo-cargo\bin\cargo.exe")) {
        $env:CARGO_HOME="$tools\nivo-cargo"
        $env:RUSTUP_HOME="$tools\nivo-rust"
        $env:Path="$env:CARGO_HOME\bin;$env:Path"
        if (!$env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR="$tools\nivo-target" }
    }
    if (!(Get-Command windres -ErrorAction SilentlyContinue) -and (Test-Path -LiteralPath "$tools\w64devkit\bin\windres.exe")) {
        $env:Path="$tools\w64devkit\bin;$env:Path"
    }
    $hostName='x86_64-pc-windows-gnu'
    $sysroot=rustc --print sysroot
    if ($LASTEXITCODE -or !(rustc -vV | Select-String -SimpleMatch "host: $hostName")) {
        throw 'Use an x86_64-pc-windows-gnu Rust toolchain.'
    }
    $env:LIBRARY_PATH="$sysroot\lib\rustlib\$hostName\lib\self-contained"
    . .\scripts\prepare-build.ps1
    $flags=@('--locked')
    if ($Offline) { $flags+='--offline' }
    $check=@()
    if ($CheckCli) { $check=@('--','--include-ignored') }
    cargo fmt --check
    if ($LASTEXITCODE) {throw 'Formatting check failed'}
    cargo test --release @flags @check
    if ($LASTEXITCODE) {throw 'Tests failed'}
    cargo build --release @flags
    if ($LASTEXITCODE) {throw 'Release build failed'}
    $meta=cargo metadata @flags --format-version 1 --filter-platform $hostName | ConvertFrom-Json
    if ($LASTEXITCODE -or !$meta.target_directory) {throw 'No Cargo package metadata'}
    $exe=Join-Path $meta.target_directory 'release\nivo.exe'
    $views=@('profiles','empty','solo','dark','switch','device-reset','small_device-reset','dark_device-reset','small_dual','small_settings','dark_settings','english','many','settings','dual','small_dual_long_mint','small_long_switch_rose','small_dual_italian','dark_many_chinese','settings_preferences','small_settings_preferences','small_italian_settings','small_chinese_settings','small_mint_dual_settings','dark_mint_settings_preferences')
    if ($Motion) {$views+='motion'}
    $views+=@('menu_rose','dark_menu_rose','small_menu_rose','menu_mint','dark_menu','many_menu_rose')
    & .\capture.ps1 -Screens $views -Executable $exe
    $notices=foreach ($pkg in ($meta.packages | Sort-Object name,version)) {
        if ($pkg.name -eq 'nivo') {continue}
        "=== $($pkg.name) $($pkg.version) | $($pkg.license) ==="
        if ($pkg.authors) { $pkg.authors -join ', ' }
        $dir = Split-Path -LiteralPath $pkg.manifest_path
        $texts = @(Get-ChildItem -LiteralPath $dir -File | Where-Object Name -Match '^(LICEN[SC]E|COPYING|NOTICE)')
        if ($pkg.name -eq 'epaint_default_fonts') {
            $texts+=@(Get-ChildItem -LiteralPath "$dir\fonts" -File -Filter '*.txt')
        }
        foreach ($file in $texts) {
            Get-Content -LiteralPath $file.FullName -Raw -Encoding utf8
        }
        ''
    }
    $notices | Set-Content -LiteralPath THIRD_PARTY.txt -Encoding utf8
    & .\scripts\check-publication.ps1 -BinaryPath $exe
    # A running tray Core locks its executable even after the UI unloads.
    # Repack identical builds without trying to overwrite the live file.
    if (!(Test-Path -LiteralPath Nivo.exe -PathType Leaf) -or
        (Get-FileHash -LiteralPath $exe).Hash -ne (Get-FileHash -LiteralPath Nivo.exe).Hash) {
        Copy-Item -LiteralPath $exe -Destination Nivo.exe -Force
    }
    Compress-Archive -LiteralPath Nivo.exe,README.md,LICENSE,THIRD_PARTY.txt,docs,CONTRIBUTING.md,SECURITY.md,CHANGELOG.md -DestinationPath Nivo-Windows-x64.zip -Force
    git archive --format=zip --output=Nivo-Source.zip HEAD
    if ($LASTEXITCODE) {throw 'Source archive failed'}
    Get-FileHash -LiteralPath Nivo.exe,Nivo-Windows-x64.zip,Nivo-Source.zip | Format-List
} finally {
    Pop-Location
}






