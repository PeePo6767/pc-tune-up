# Builds "PC Tune-Up.exe". Needs Rust and Microsoft's C++ build tools; the README says where to get them.
# Use -Test to run the checks instead, or -Screenshots to redraw the README pictures.
param([switch]$Test, [switch]$Screenshots, [string]$Output = (Join-Path $PSScriptRoot 'PC Tune-Up.exe'))
$ErrorActionPreference = 'Stop'
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { throw 'Rust is not installed. Get it from https://rustup.rs and try again.' }

$manifest = Join-Path $PSScriptRoot 'Cargo.toml'
if ($Test) {
    cargo test --locked --no-fail-fast --manifest-path $manifest
    exit $LASTEXITCODE
}
if ($Screenshots) {
    cargo test --locked --manifest-path $manifest --test pictures -- --ignored --nocapture
    exit $LASTEXITCODE
}

# Rust notes in the program where its libraries were on this PC. Leave out the user name in those paths.
$private = "target.x86_64-pc-windows-msvc.rustflags=['''--remap-path-prefix=$env:USERPROFILE=~''']"
cargo build --release --locked --manifest-path $manifest --config $private
if ($LASTEXITCODE) { throw 'Build failed.' }
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $PSScriptRoot 'target' }
Copy-Item (Join-Path $target 'release\pc-tune-up.exe') $Output
"Built $Output"
