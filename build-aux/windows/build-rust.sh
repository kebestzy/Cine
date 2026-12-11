#!/usr/bin/env bash
# Build only in MSYS2 UCRT64. Python is a Blueprint build tool, never a runtime.
# Output is separate from build-win/ and the existing Python pipeline.
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail
shopt -s nullglob
export LC_ALL=C.UTF-8

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
PREFIX=${MINGW_PREFIX:?run in MSYS2 UCRT64}
OUT="$ROOT/build-rust-win"
DIST="$OUT/Cine"
META="$OUT/metadata"
TARGET=x86_64-pc-windows-gnu
[[ ${MSYSTEM:-} == UCRT64 && $PREFIX == /ucrt64 ]] || {
    echo 'Rust packaging requires MSYS2 UCRT64, not rustup GNU or MSVC.' >&2; exit 1;
}
mkdir -p "$META"
exec > >(tee "$META/build.log") 2>&1
trap 'echo "FAILED at line $LINENO: $BASH_COMMAND" >&2' ERR
# Keep failure logs from this invocation; discard stale artifacts on a rerun.
rm -rf "$DIST" "$OUT/assets" "$OUT/installer"
mkdir -p "$DIST"/{bin,lib/gio/modules,share/cine,share/locale,licenses}

for tool in cargo rustc gcc objdump pkg-config; do
    path=$(command -v "$tool")
    [[ $path == "$PREFIX/bin/"* ]] || {
        echo "Wrong toolchain: $tool resolves to $path" >&2; exit 1;
    }
done
export CARGO_TARGET_DIR="$OUT/target"
export CARGO_BUILD_TARGET="$TARGET"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=$(cygpath -aw "$PREFIX/bin/gcc.exe")
export CC="$CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER"
export PKG_CONFIG
PKG_CONFIG=$(cygpath -aw "$(command -v pkg-config)")
export PKG_CONFIG_PATH="$PREFIX/lib/pkgconfig:$PREFIX/share/pkgconfig"
# Do not allow runner rustup/MSVC overrides to silently change the ABI.
unset RUSTUP_TOOLCHAIN RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER CARGO_ENCODED_RUSTFLAGS
export RUSTFLAGS=''

{
    git -C "$ROOT" rev-parse HEAD
    printf 'MSYSTEM=%s\nPREFIX=%s\n' "$MSYSTEM" "$PREFIX"
    command -v cargo rustc gcc objdump pkg-config
    cargo -V
    rustc -vV
    rustc --print cfg --target "$TARGET"
    rustc --print target-libdir --target "$TARGET"
    gcc -v
    pkg-config --modversion gtk4 libadwaita-1 mpv glib-2.0
    blueprint-compiler --version
    pacman -Q
} > "$META/toolchain.txt" 2>&1
pacman -Q > "$META/msys2-packages.txt"
# Full package metadata records upstream URLs, licenses, build dates and packagers.
pacman -Qi > "$META/msys2-package-details.txt"
pkg-config --atleast-version=4.20 gtk4
pkg-config --atleast-version=1.8 libadwaita-1

# Probe both compilers before building the workspace. Checking the Rust stdlib's
# final PE imports matters: a target triple alone does not identify its CRT.
cat > "$OUT/probe.c" <<'C'
#include <stdio.h>
int main(void) { return puts("C UCRT64 probe") < 0; }
C
cat > "$OUT/probe.rs" <<'RS'
fn main() { println!("Rust UCRT64 probe"); }
RS
gcc -O2 -o "$OUT/probe-c.exe" "$OUT/probe.c"
rustc --target "$TARGET" -C "linker=$CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER" \
    -o "$OUT/probe-rust.exe" "$OUT/probe.rs"
for probe in "$OUT/probe-c.exe" "$OUT/probe-rust.exe"; do
    objdump -p "$probe" > "$META/$(basename "$probe").pe.txt"
    # UCRT imports may be a direct ucrtbase.dll or CRT API sets.
    grep -Eiq 'DLL Name: (ucrtbase\.dll|api-ms-win-crt-)' "$META/$(basename "$probe").pe.txt" || {
        echo "No UCRT import in $probe" >&2; exit 1;
    }
    if grep -Eiq 'DLL Name: (msvcrt|msys-2\.0)\.dll' "$META/$(basename "$probe").pe.txt"; then
        echo "Unexpected legacy/MSYS CRT in $probe" >&2; exit 1;
    fi
    "$probe"
done

# Resource compilation MUST precede all Cargo commands that build cine-app.
bash "$ROOT/build-aux/rust/compile-resources.sh" "$OUT/assets"
export CINE_RESOURCE_FILE
CINE_RESOURCE_FILE=$(cygpath -aw "$OUT/assets/cine.gresource")
printf 'CINE_RESOURCE_FILE=%s\nCINE_SMOKE_TEST=1\n' "$CINE_RESOURCE_FILE" > "$META/build-environment.txt"

cd "$ROOT/rust"
if [[ ! -f Cargo.lock ]]; then
    cargo generate-lockfile 2>&1 | tee "$META/cargo-generate-lockfile.log"
else
    echo 'Using committed Cargo.lock' > "$META/cargo-generate-lockfile.log"
fi
cp Cargo.lock "$OUT/Cargo.lock"
# The first generated lock is an artifact for review/commit, never an implicit
# dependency update on later builds. Every compile/test below uses --locked.
cargo metadata --locked --format-version 1 > "$META/cargo-metadata.json"
cargo tree --locked --duplicates > "$META/cargo-duplicates.txt"
cargo tree --locked -p cine-app > "$META/cargo-tree.txt"
if command -v rustfmt >/dev/null; then
    cargo fmt --all 2>&1 | tee "$META/cargo-fmt.log"
    git -C "$ROOT" diff --binary -- rust > "$OUT/rust-format.patch"
else
    echo 'rustfmt is not packaged in this runner; formatting check skipped.' > "$META/cargo-fmt.log"
fi
cargo test --locked -p cine-core -p cine-mpv -p cine-app 2>&1 | tee "$META/cargo-test.log"
cargo build --locked --release -p cine-app --bin cine-rs --message-format=json-render-diagnostics \
    > >(tee "$META/cargo-build.jsonl") 2> >(tee "$META/cargo-build.log" >&2)
cp "$CARGO_TARGET_DIR/$TARGET/release/cine-rs.exe" "$DIST/bin/"
# This version is also consumed by the unmodified installer script.
VERSION=$(awk -F "'" '/^[[:space:]]*version:/ {print $2; exit}' "$ROOT/meson.build")
[[ $VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+([.][0-9]+)?$ ]] || {
    echo "Installer version must be numeric: $VERSION" >&2; exit 1;
}
printf '%s\n' "$VERSION" > "$DIST/VERSION"

mkdir -p "$DIST/share/glib-2.0/schemas"
cp "$PREFIX"/share/glib-2.0/schemas/*.xml "$DIST/share/glib-2.0/schemas/"
cp "$ROOT"/data/*.gschema.xml "$DIST/share/glib-2.0/schemas/"
glib-compile-schemas --strict "$DIST/share/glib-2.0/schemas"
for po in "$ROOT"/po/*.po; do
    lang=$(basename "$po" .po)
    mkdir -p "$DIST/share/locale/$lang/LC_MESSAGES"
    msgfmt --check -o "$DIST/share/locale/$lang/LC_MESSAGES/cine.mo" "$po"
done
for mo in "$PREFIX"/share/locale/*/LC_MESSAGES/{iso_639-2,gtk40,glib20,libadwaita}.mo; do
    lang=$(basename "$(dirname "$(dirname "$mo")")")
    mkdir -p "$DIST/share/locale/$lang/LC_MESSAGES"
    cp "$mo" "$DIST/share/locale/$lang/LC_MESSAGES/"
done
mkdir -p "$DIST/share/iso-codes/json"
cp "$PREFIX/share/iso-codes/json/iso_639-2.json" "$DIST/share/iso-codes/json/"
cp -r "$ROOT/src/shaders" "$DIST/share/cine/"
cp -r "$PREFIX/share/icons" "$DIST/share/"
cp -r "$ROOT/data/icons/hicolor/." "$DIST/share/icons/hicolor/"
for dir in gtk-4.0 fonts; do
    [[ ! -d $PREFIX/share/$dir ]] || cp -r "$PREFIX/share/$dir" "$DIST/share/"
done
mkdir -p "$DIST/etc"
cp -rL "$PREFIX/etc/fonts" "$DIST/etc/"
# Use relative font data and the user's cache, not the CI prefix/cache. Keep
# MSYS2's conf.d rules but replace its generated installation-specific root.
cat > "$DIST/etc/fonts/fonts.conf" <<'XML'
<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
<fontconfig>
  <dir>WINDOWSFONTDIR</dir>
  <dir>WINDOWSUSERFONTDIR</dir>
  <dir prefix="relative">../../share/fonts</dir>
  <cachedir>LOCAL_APPDATA_FONTCONFIG_CACHE</cachedir>
  <include ignore_missing="yes" prefix="relative">conf.d</include>
  <config><rescan><int>30</int></rescan></config>
</fontconfig>
XML
# Plugin caches use basenames; pixbuf's absolute-path cache is generated by the
# launcher after relocation. Only DLLs are needed, never .a/.la or GI typelibs.
for plugin_dir in gio/modules gdk-pixbuf-2.0/2.10.0/loaders; do
    mkdir -p "$DIST/lib/$plugin_dir"
    for plugin in "$PREFIX/lib/$plugin_dir/"*.dll; do
        cp "$plugin" "$DIST/lib/$plugin_dir/"
    done
done
[[ -n $(find "$DIST/lib/gdk-pixbuf-2.0" -iname '*.dll' -print -quit) ]] || {
    echo 'No pixbuf loader plugins were packaged.' >&2; exit 1;
}
gio-querymodules "$DIST/lib/gio/modules"
cp "$PREFIX/bin/gdk-pixbuf-query-loaders.exe" "$DIST/bin/"

# Official standalone helper only. The workflow optionally downloads and checks
# it; never copy the MSYS2 Python entry point named yt-dlp.exe.
if [[ -f $OUT/downloads/yt-dlp.exe ]]; then
    cp "$OUT/downloads/yt-dlp.exe" "$DIST/bin/"
    cp "$OUT/downloads/yt-dlp-LICENSE" "$DIST/licenses/"
    "$DIST/bin/yt-dlp.exe" --version > "$META/yt-dlp-version.txt"
fi

# Build the icon and embed it in the real C launcher as well as the installer.
mkdir -p "$OUT/icon"
SVG="$ROOT/data/icons/hicolor/scalable/apps/io.github.diegopvlk.Cine.svg"
for size in 16 24 32 48 64 128 256; do
    rsvg-convert -w "$size" -h "$size" "$SVG" -o "$OUT/icon/$size.png"
done
icotool -c -o "$OUT/cine.ico" "$OUT"/icon/{16,24,32,48,64,128,256}.png
printf '1 ICON "%s"\n' "$(cygpath -am "$OUT/cine.ico")" > "$OUT/icon/launcher.rc"
windres -i "$OUT/icon/launcher.rc" -o "$OUT/icon/launcher.o"
gcc -std=c11 -O2 -Wall -Wextra -Werror -municode -mwindows \
    -o "$DIST/Cine.exe" "$ROOT/build-aux/windows/launcher-rust.c" \
    "$OUT/icon/launcher.o" -lshell32 -luser32
cp "$ROOT/build-aux/windows/Cine.iss" "$OUT/Cine.iss"

# Index only the bundled files and this toolchain's DLLs. Never search PATH,
# /usr/bin or arbitrary runner directories. Key names are case insensitive.
declare -A DLL_SOURCE=() SCANNED=() OWNER=()
QUEUE=()
while IFS= read -r -d '' file; do
    name=${file##*/}; key=${name,,}
    [[ -n ${DLL_SOURCE[$key]:-} ]] || DLL_SOURCE[$key]=$file
done < <(find "$PREFIX/bin" -maxdepth 1 -type f -iname '*.dll' -print0)
while IFS= read -r -d '' file; do
    name=${file##*/}; key=${name,,}
    if [[ $file == "$DIST/bin/"* ]]; then DLL_SOURCE[$key]=$file; fi
    QUEUE+=("$file")
done < <(find "$DIST" -type f \( -iname '*.exe' -o -iname '*.dll' \) -print0)

# Explicit roots for libraries loaded with LoadLibrary rather than PE imports.
# GTK/adwaita/mpv are mandatory even if an early app spike doesn't link them yet.
for root in libgtk-4-1.dll libadwaita-1-0.dll libmpv-2.dll libepoxy-0.dll; do
    [[ -n ${DLL_SOURCE[$root]:-} ]] || { echo "Missing dynamic root: $root" >&2; exit 1; }
    cp "${DLL_SOURCE[$root]}" "$DIST/bin/"
    DLL_SOURCE[$root]="$DIST/bin/$root"
    QUEUE+=("$DIST/bin/$root")
done
# glib-networking's TLS and proxy backends are covered as GIO plugins above.
# Vulkan and ANGLE loaders are optional GTK/mpv backends when supplied by MSYS2.
for root in vulkan-1.dll libEGL.dll libGLESv2.dll; do
    key=${root,,}
    if [[ -n ${DLL_SOURCE[$key]:-} && ! -f $DIST/bin/$root ]]; then
        cp "${DLL_SOURCE[$key]}" "$DIST/bin/"
        DLL_SOURCE[$key]="$DIST/bin/$root"
        QUEUE+=("$DIST/bin/$root")
    fi
done
SYSTEM_DIR=$(cygpath -u "${WINDIR:-C:\\Windows}")/System32
system_import() {
    local name=${1,,}
    case "$name" in
        api-ms-win-*|ext-ms-win-*) return 0 ;;
        # Windows OS contracts only. A random DLL found on the runner is not
        # evidence it is available on the user's supported Windows installation.
        advapi32.dll|avicap32.dll|avrt.dll|bcrypt.dll|bcryptprimitives.dll|cabinet.dll|\
        cfgmgr32.dll|clbcatq.dll|combase.dll|comctl32.dll|comdlg32.dll|crypt32.dll|\
        cryptbase.dll|cryptnet.dll|cryptsp.dll|d2d1.dll|d3d9.dll|d3d11.dll|d3d12.dll|\
        d3dcompiler_47.dll|dbghelp.dll|dcomp.dll|devobj.dll|dinput8.dll|dnsapi.dll|\
        dsound.dll|dwmapi.dll|dwrite.dll|dxgi.dll|dxva2.dll|evr.dll|fwpuclnt.dll|\
        gdi32.dll|gdi32full.dll|gdiplus.dll|hid.dll|imm32.dll|iphlpapi.dll|kernel32.dll|\
        kernelbase.dll|ksuser.dll|mf.dll|mfplat.dll|mfreadwrite.dll|mfuuid.dll|\
        mmdevapi.dll|mpr.dll|msacm32.dll|msasn1.dll|msimg32.dll|msvcrt.dll|\
        mswsock.dll|ncrypt.dll|netapi32.dll|normaliz.dll|ntdll.dll|ole32.dll|\
        oleacc.dll|oleaut32.dll|opengl32.dll|pdh.dll|powrprof.dll|profapi.dll|\
        propsys.dll|psapi.dll|rasapi32.dll|rpcrt4.dll|rsaenh.dll|secur32.dll|\
        setupapi.dll|shcore.dll|shell32.dll|shlwapi.dll|sspicli.dll|ucrtbase.dll|\
        urlmon.dll|user32.dll|userenv.dll|usp10.dll|uxtheme.dll|version.dll|\
        vfw32.dll|virtdisk.dll|wevtapi.dll|windowscodecs.dll|winhttp.dll|\
        wininet.dll|winmm.dll|winspool.drv|winsta.dll|wintrust.dll|wlanapi.dll|\
        wldap32.dll|ws2_32.dll|wsock32.dll|wtsapi32.dll|xmllite.dll)
            [[ -f $SYSTEM_DIR/$name ]] ;;
        *) return 1 ;;
    esac
}
imports_of() {
    # Write then parse, so an objdump failure cannot disappear in process substitution.
    objdump -p "$1" > "$META/last-pe.txt"
    grep -q 'pei-x86-64' "$META/last-pe.txt" || {
        echo "Not an x64 PE: $1" >&2; exit 1;
    }
    IMPORTS=()
    mapfile -t IMPORTS < <(awk '/DLL Name:/ {sub(/^.*DLL Name: /, ""); sub(/\r$/, ""); print}' "$META/last-pe.txt")
}
printf 'binary\timport\tresolution\n' > "$META/pe-imports.tsv"
index=0
while (( index < ${#QUEUE[@]} )); do
    file=${QUEUE[$index]}; index=$((index + 1))
    [[ -z ${SCANNED[$file]:-} ]] || continue
    SCANNED[$file]=1
    imports_of "$file"
    for import in "${IMPORTS[@]}"; do
        key=${import,,}
        case "$key" in
            msys-2.0.dll|cygwin1.dll|python*.dll|libpython*.dll)
                echo "Forbidden runtime dependency: $file -> $import" >&2; exit 1 ;;
        esac
        if system_import "$key"; then
            printf '%s\t%s\tWindows\n' "${file#"$DIST/"}" "$import" >> "$META/pe-imports.tsv"
            continue
        fi
        src=${DLL_SOURCE[$key]:-}
        [[ -n $src ]] || { echo "UNRESOLVED: $file -> $import" >&2; exit 1; }
        dest="$DIST/bin/${src##*/}"
        if [[ $src != "$dest" ]]; then
            cp "$src" "$dest"
            DLL_SOURCE[$key]=$dest
        fi
        QUEUE+=("$dest")
        printf '%s\t%s\tbin/%s\n' "${file#"$DIST/"}" "$import" "${dest##*/}" >> "$META/pe-imports.tsv"
    done
done
# Do not ship any build-language runtime/introspection data, even accidentally.
if find "$DIST" \( -iname '*python*' -o -iname '*.pyd' -o -iname '*.typelib' -o \
    -iname 'msys-2.0.dll' -o -iname 'girepository-*' \) -print | grep .; then
    echo 'Forbidden build runtime in bundle.' >&2; exit 1
fi
# Scan each delivered PE again; this verifies the actual final tree, including
# plugin directories and helper executables, rather than just initial roots.
while IFS= read -r -d '' file; do
    imports_of "$file"
    for import in "${IMPORTS[@]}"; do
        key=${import,,}
        system_import "$key" && continue
        [[ -f $DIST/bin/$import ]] || { echo "Final unresolved import: $file -> $import" >&2; exit 1; }
    done
done < <(find "$DIST" -type f \( -iname '*.exe' -o -iname '*.dll' \) -print0)
rm "$META/last-pe.txt"

# Preserve license notices for the native packages that own bundled binaries.
cp "$ROOT/LICENSE" "$DIST/licenses/Cine-LICENSE"
while IFS= read -r -d '' file; do
    name=${file##*/}; key=${name,,}
    src="$PREFIX/bin/$name"
    if [[ $file == "$DIST/lib/"* ]]; then src="$PREFIX/lib/${file#"$DIST/lib/"}"; fi
    if [[ -f $src ]]; then
        pkg=$(pacman -Qoq "$src")
        OWNER[$pkg]=1
    fi
done < <(find "$DIST" -type f \( -iname '*.dll' -o -name gdk-pixbuf-query-loaders.exe \) -print0)
for pkg in "${!OWNER[@]}"; do
    printf '%s\n' "$pkg" >> "$META/bundled-native-packages.txt"
    while IFS= read -r notice; do
        [[ -f $notice ]] || continue
        mkdir -p "$DIST/licenses/$pkg"
        cp "$notice" "$DIST/licenses/$pkg/"
    done < <(pacman -Qlq "$pkg" | grep '/share/licenses/' || true)
done
sort -u -o "$META/bundled-native-packages.txt" "$META/bundled-native-packages.txt"
# cargo metadata is the machine-readable crate inventory. These files are build
# provenance, not a claim that the release's source/license audit is complete.
cp "$META/msys2-packages.txt" "$DIST/licenses/"
cp "$OUT/Cargo.lock" "$DIST/licenses/"
cp "$META/cargo-metadata.json" "$DIST/licenses/"
(
    cd "$DIST"
    find . -type f -print0 | sort -z | xargs -0 sha256sum
) > "$META/bundle-sha256.txt"
printf 'Bundle: %s\nPE files checked: %s\n' "$DIST" "${#SCANNED[@]}"
du -sh "$DIST"
