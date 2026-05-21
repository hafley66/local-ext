# local-ext tasks. `just <recipe>`  (https://github.com/casey/just)
# The viewer embeds the server, so it is the shippable artifact.

viewer := "viewer/Cargo.toml"
server := "server/Cargo.toml"

# list recipes
default:
    @just --list

# run the GUI (also serves the extension)
run:
    cargo run --manifest-path {{viewer}}

# run the headless server only
serve:
    cargo run --manifest-path {{server}}

# debug build of everything
build:
    cargo build --manifest-path {{viewer}}

check:
    cargo check --manifest-path {{viewer}}

fmt:
    cargo fmt --manifest-path {{viewer}}
    cargo fmt --manifest-path {{server}}

clean:
    cargo clean --manifest-path {{viewer}}
    cargo clean --manifest-path {{server}}

# --- release builds -------------------------------------------------------
# macOS: universal-ish (both arches). Run on a Mac.
build-mac:
    rustup target add aarch64-apple-darwin x86_64-apple-darwin
    cargo build --release --manifest-path {{viewer}} --target aarch64-apple-darwin
    cargo build --release --manifest-path {{viewer}} --target x86_64-apple-darwin
    @echo "binaries:"
    @echo "  viewer/target/aarch64-apple-darwin/release/local-ext-viewer"
    @echo "  viewer/target/x86_64-apple-darwin/release/local-ext-viewer"

# Windows release (.exe), native (run this on Windows)
build-windows:
    rustup target add x86_64-pc-windows-msvc
    cargo build --release --manifest-path {{viewer}} --target x86_64-pc-windows-msvc
    @echo "binary: viewer/target/x86_64-pc-windows-msvc/release/local-ext-viewer.exe"

# Windows release cross-compiled from macOS/Linux.
# Needs the gnu toolchain + linker first: brew install mingw-w64  (apt: gcc-mingw-w64)
build-windows-cross:
    rustup target add x86_64-pc-windows-gnu
    cargo build --release --manifest-path {{viewer}} --target x86_64-pc-windows-gnu
    @echo "binary: viewer/target/x86_64-pc-windows-gnu/release/local-ext-viewer.exe"
