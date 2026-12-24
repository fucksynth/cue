# build cue.

use Windows x64, Rust stable MSVC, Visual Studio C++ Build Tools and Windows SDK. run from the repo in Developer PowerShell with rc.exe in PATH or set CUE_RC to its full path.

    cargo test --locked --release
    cargo build --locked --release

## maintainers

bump the package version in Cargo.toml and refresh Cargo.lock. build from a clean checkout. the signing key stays in Windows CNG on the release machine. never commit credentials or settings.

    ./scripts/sign.ps1 -Exe target/release/cue.exe
    $env:CUE_ARTIFACT = (Resolve-Path target/release/cue.exe).Path
    $env:CUE_SIGNATURE = "$env:CUE_ARTIFACT.sig"
    cargo test --release --locked signed_release -- --ignored

create a draft release tagged vX.Y.Z at the tested commit, upload cue.exe and cue.exe.sig together and publish as latest stable. the 64-byte signature binds the version and SHA-256 digest to the embedded public key. this signature is for the updater, not Windows Authenticode. keep the same public key for existing clients.
