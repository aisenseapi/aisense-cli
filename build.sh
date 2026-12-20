#!/usr/bin/env bash
# Builds and tests the program for the system this runs on, packs it into dist/, and tries what came out of the archive.
#
#   bash build.sh <name> <target> [<target>]
#
#   bash build.sh windows-x64 x86_64-pc-windows-msvc
#   bash build.sh macos aarch64-apple-darwin x86_64-apple-darwin
#
# The two kinds of Mac become one program. The archive has the program, README.md, LICENSE and the licenses of what the
# program is compiled from. Its name has no version, so a link to the latest release stays the same. Nothing here calls the
# service.
set -euo pipefail
cd "$(dirname "$0")"

fail() { echo "build: $*" >&2; exit 1; }

name="${1:-}"
[ $# -ge 2 ] || fail "use: bash build.sh <name> <target> [<target>]"
shift
version="$(sed -n 's/^version = "\([0-9.]*\)"$/\1/p' Cargo.toml | head -n 1)"
folder="aisense-$name"
toolchain="$(rustc --print sysroot)"
program=aisense
case "$1" in *-windows-*) program=aisense.exe ;; esac

# The C runtime of Windows is linked in, so the program starts on a machine that has no Visual C++ package.
export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS="-C target-feature=+crt-static"
export CC_x86_64_unknown_linux_musl=musl-gcc CC_aarch64_unknown_linux_musl=musl-gcc

cargo fetch --locked
built=()
for target in "$@"; do
    echo "== $target"
    case "$target" in *-linux-musl)
        # The notice of musl names a version, and the toolchain brings the library.
        libc="$toolchain/lib/rustlib/$target/lib/self-contained/libc.a"
        musl="$(strings "$libc" | grep -E -x '1\.[0-9]+\.[0-9]+' | sort -u || true)"
        [ -f "vendor/musl-$musl-COPYRIGHT.txt" ] || fail "the toolchain links musl '$musl', and vendor/ has no notice of it"
        echo "musl $musl" ;;
    esac
    if [ "$target" = x86_64-apple-darwin ] && [ "$(uname -m)" = arm64 ] && ! arch -x86_64 /usr/bin/true 2>/dev/null; then
        echo "not tested here: this Mac does not run programs for Intel"
    else
        cargo test --locked --offline --target "$target"
    fi
    cargo build --release --locked --offline --target "$target"
    built+=("${CARGO_TARGET_DIR:-target}/$target/release/$program")
done

rm -rf "dist/$folder" dist/"$folder".*
mkdir -p "dist/$folder"
if [ ${#built[@]} -eq 1 ]; then cp "${built[0]}" "dist/$folder/$program"; else lipo -create -output "dist/$folder/$program" "${built[@]}"; fi
cp README.md LICENSE vendor/THIRD-PARTY-LICENSES.txt "$toolchain/share/doc/rust/COPYRIGHT-library.html" "dist/$folder/"

case "$program" in
    *.exe) archive="$folder.zip"; tar="$(cygpath -u "$SYSTEMROOT")/System32/tar.exe"; ( cd dist && "$tar" -a -c -f "$archive" "$folder" ) ;;
    *) archive="$folder.tar.gz"; tar=tar; chmod 755 "dist/$folder/$program"; ( cd dist && tar -czf "$archive" "$folder" ) ;;
esac
rm -rf "dist/$folder"

# What a user gets: the archive, unpacked somewhere else.
place="$(mktemp -d)"
trap 'rm -rf "$place"' EXIT
cp "dist/$archive" "$place/"
( cd "$place" && "$tar" -xf "$archive" )
unpacked="$place/$folder"
run="$unpacked/$program"

[ "$(ls "$unpacked" | wc -l)" -eq 5 ] || fail "the archive should hold five files"
[ "$("$run" --version)" = "aisense $version" ] || fail "the program says another version"
"$run" licenses | cmp - "$unpacked/THIRD-PARTY-LICENSES.txt" || fail "the program prints other licenses than the archive holds"
grep -q 'Copyright notices for The Rust Standard Library' "$unpacked/COPYRIGHT-library.html" || fail "the notices of the Rust library are not what they should be"
# Nothing listens on this port, so the program stops before it asks the service for anything.
said="$("$run" tunnel 47123 --public 2>&1)" && fail "a tunnel to a port with nothing on it began"
[ "$said" = "aisense: Nothing answers on 127.0.0.1:47123. Start your service first." ] || fail "on an empty port it said: $said"

# It brings what it needs, and asks the system for the system's own libraries alone. Each list is read first, so a
# tool that is missing stops the build and is never taken for an empty list.
case "$name" in
    linux*)
        needs="$(readelf -h -d "$run")"
        case "$needs" in *"ELF Header"*) ;; *) fail "the program could not be read" ;; esac
        case "$needs" in *NEEDED*) fail "the program needs a library of the machine: $needs" ;; esac ;;
    windows*)
        needs="$(grep -a -i -o -E '[a-z0-9_-]+\.dll' "$run" | tr 'A-Z' 'a-z' | sort -u)"
        case "$needs" in *kernel32.dll*) ;; *) fail "the program could not be read" ;; esac
        case "$needs" in *vcruntime*|*msvcp*|*api-ms-win-crt*|*ucrtbase*) fail "the program needs the Visual C++ package: $needs" ;; esac ;;
    macos*)
        for kind in arm64 x86_64; do lipo "$run" -verify_arch "$kind" || fail "the program is not for $kind"; done
        needs="$(otool -L "$run" | grep -E '^[[:space:]]' | awk '{print $1}' | sort -u)"
        case "$needs" in *libSystem*) ;; *) fail "the program could not be read" ;; esac
        [ -z "$(echo "$needs" | grep -v -E '^(/usr/lib/|/System/Library/)' || true)" ] || fail "the program needs a library that is not the system's: $needs"
        if arch -x86_64 /usr/bin/true 2>/dev/null; then [ "$(arch -x86_64 "$run" --version)" = "aisense $version" ] || fail "the Intel part does not run"; echo "the Intel part ran too"; fi ;;
esac

sum="$( (command -v sha256sum >/dev/null && sha256sum "dist/$archive" || shasum -a 256 "dist/$archive") | cut -c1-64)"
line="$archive, $(wc -c < "dist/$archive" | tr -d ' ') bytes, the program $(wc -c < "$run" | tr -d ' ') bytes, SHA-256 $sum"
echo "build: $line"
[ -z "${GITHUB_STEP_SUMMARY:-}" ] || echo "- $line" >> "$GITHUB_STEP_SUMMARY"
