#!/usr/bin/env bash
# Separate Win32/D3D11 experiment. Run only in MSYS2 UCRT64.
# Keep build-rust.sh and the GTK/installer pipeline independent.
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail
shopt -s nullglob
export LC_ALL=C.UTF-8

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
PREFIX=${MINGW_PREFIX:?run in MSYS2 UCRT64}
OUT="$ROOT/build-native-win"
DIST="$OUT/Cine-Native-Experiment"
META="$OUT/metadata"
TARGET=x86_64-pc-windows-gnu
[[ ${MSYSTEM:-} == UCRT64 && $PREFIX == /ucrt64 ]] || {
    echo 'Native packaging requires MSYS2 UCRT64, not rustup GNU or MSVC.' >&2; exit 1;
}
mkdir -p "$META"
exec > >(tee "$META/build.log") 2>&1
trap 'echo "FAILED at line $LINENO: $BASH_COMMAND" >&2' ERR
rm -rf "$DIST"
mkdir -p "$DIST/licenses" "$DIST/share/glib-2.0/schemas" "$DIST/share/locale"
cp "$ROOT/data/io.github.diegopvlk.Cine.gschema.xml" "$DIST/share/glib-2.0/schemas/"
glib-compile-schemas --strict "$DIST/share/glib-2.0/schemas"
python "$ROOT/build-aux/windows/native-assets.py" "$ROOT" "$DIST"
for catalog in "$ROOT"/po/*.po; do
    language=${catalog##*/}; language=${language%.po}
    mkdir -p "$DIST/share/locale/$language/LC_MESSAGES"
    msgfmt --check -o "$DIST/share/locale/$language/LC_MESSAGES/cine.mo" "$catalog"
done
VERSION=$(awk -F "'" '/^[[:space:]]*version:/ {print $2; exit}' "$ROOT/meson.build")
[[ $VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+([.][0-9]+)?$ ]] || { echo "Invalid version: $VERSION" >&2; exit 1; }
printf '%s\n' "$VERSION" > "$DIST/VERSION"
mkdir -p "$OUT/icon"
for size in 16 24 32 48 64 128 256; do
    rsvg-convert -w "$size" -h "$size" "$ROOT/data/icons/hicolor/scalable/apps/io.github.diegopvlk.Cine.svg" -o "$OUT/icon/$size.png"
done
icotool -c -o "$OUT/cine.ico" "$OUT"/icon/{16,24,32,48,64,128,256}.png
cp "$ROOT/build-aux/windows/Cine-Native.iss" "$OUT/Cine-Native.iss"
cp "$OUT/cine.ico" "$DIST/cine.ico"
# libass/fontconfig must find the user's installed fonts after relocation.
mkdir -p "$DIST/etc"
cp -rL "$PREFIX/etc/fonts" "$DIST/etc/"
cat > "$DIST/etc/fonts/fonts.conf" <<'XML'
<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
<fontconfig>
  <dir>WINDOWSFONTDIR</dir>
  <dir>WINDOWSUSERFONTDIR</dir>
  <cachedir>LOCAL_APPDATA_FONTCONFIG_CACHE</cachedir>
  <include ignore_missing="yes" prefix="relative">conf.d</include>
  <config><rescan><int>30</int></rescan></config>
</fontconfig>
XML
# Only the verified standalone helper is distributed; no system Python runtime.
cp "$OUT/downloads/yt-dlp.exe" "$DIST/"
cp "$OUT/downloads/yt-dlp-LICENSE" "$DIST/licenses/"
"$DIST/yt-dlp.exe" --version > "$META/yt-dlp-version.txt"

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
    pkg-config --modversion mpv
} > "$META/toolchain.txt" 2>&1
pacman -Q > "$META/msys2-packages.txt"
pacman -Qi > "$META/msys2-package-details.txt"

# Verify the actual compiler runtimes, not just the Rust target triple.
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
    grep -Eiq 'DLL Name: (ucrtbase\.dll|api-ms-win-crt-)' "$META/$(basename "$probe").pe.txt" || {
        echo "No UCRT import in $probe" >&2; exit 1;
    }
    if grep -Eiq 'DLL Name: (msvcrt|msys-2\.0)\.dll' "$META/$(basename "$probe").pe.txt"; then
        echo "Unexpected legacy/MSYS CRT in $probe" >&2; exit 1;
    fi
    "$probe"
done

cd "$ROOT/rust"
# A newly added workspace member can require a lock update even when the file
# already exists. Do not turn unrelated registry/network errors into updates.
if [[ ! -f Cargo.lock ]]; then
    cargo generate-lockfile 2>&1 | tee "$META/cargo-generate-lockfile.log"
fi
if ! cargo metadata --locked --filter-platform "$TARGET" --format-version 1 \
    > "$META/cargo-metadata.json" 2> "$META/cargo-metadata.log"; then
    if grep -Eiq 'lock file .*needs to be updated|lockfile needs to be updated|cannot update the lock file' "$META/cargo-metadata.log"; then
        cargo generate-lockfile 2>&1 | tee "$META/cargo-generate-lockfile.log"
        cargo metadata --locked --filter-platform "$TARGET" --format-version 1 \
            > "$META/cargo-metadata.json" 2>> "$META/cargo-metadata.log"
    else
        cat "$META/cargo-metadata.log" >&2
        exit 1
    fi
fi
cp Cargo.lock "$OUT/Cargo.lock"
git -C "$ROOT" diff --binary -- rust/Cargo.lock > "$META/cargo-lock.patch"
cargo tree --locked -p cine-win32 --target "$TARGET" > "$META/cargo-tree.txt"
cargo tree --locked -p cine-win32 --target "$TARGET" --duplicates > "$META/cargo-duplicates.txt"
export GSETTINGS_SCHEMA_DIR
GSETTINGS_SCHEMA_DIR=$(cygpath -aw "$DIST/share/glib-2.0/schemas")
cargo test --locked -p cine-core -p cine-mpv -p cine-win32 2>&1 | tee "$META/cargo-test.log"
cargo build --locked --release -p cine-win32 --bin cine-win32 --message-format=json-render-diagnostics \
    > >(tee "$META/cargo-build.jsonl") 2> >(tee "$META/cargo-build.log" >&2)
# Windows loads the DLLs beside the real executable; there is no launcher.
cp "$CARGO_TARGET_DIR/$TARGET/release/cine-win32.exe" "$DIST/Cine-Native.exe"

# Adapted from build-rust.sh: case-insensitive, recursive PE closure, restricted
# to UCRT64 bin and explicit OS contracts. Never resolve from arbitrary PATH.
declare -A DLL_SOURCE=() SCANNED=() OWNER=()
QUEUE=("$DIST/Cine-Native.exe" "$DIST/yt-dlp.exe")
while IFS= read -r -d '' file; do
    name=${file##*/}; key=${name,,}
    [[ -n ${DLL_SOURCE[$key]:-} ]] || DLL_SOURCE[$key]=$file
done < <(find "$PREFIX/bin" -maxdepth 1 -type f -iname '*.dll' -print0)
# mpv is mandatory even if linked dynamically by the app. Retain the optional
# Vulkan/ANGLE backends from the existing packager when supplied by MSYS2.
for root in libmpv-2.dll vulkan-1.dll libEGL.dll libGLESv2.dll; do
    key=${root,,}
    src=${DLL_SOURCE[$key]:-}
    if [[ -z $src ]]; then
        [[ $key != libmpv-2.dll ]] || { echo "Missing dynamic root: $root" >&2; exit 1; }
        continue
    fi
    cp "$src" "$DIST/"
    DLL_SOURCE[$key]="$DIST/${src##*/}"
    QUEUE+=("${DLL_SOURCE[$key]}")
done
SYSTEM_DIR=$(cygpath -u "${WINDIR:-C:\\Windows}")/System32
system_import() {
    local name=${1,,}
    case "$name" in
        api-ms-win-*|ext-ms-win-*) return 0 ;;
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
        dest="$DIST/${src##*/}"
        if [[ $src != "$dest" ]]; then
            cp "$src" "$dest"
            DLL_SOURCE[$key]=$dest
        fi
        QUEUE+=("$dest")
        printf '%s\t%s\t%s\n' "${file#"$DIST/"}" "$import" "${dest##*/}" >> "$META/pe-imports.tsv"
    done
done
# Keep every imported codec/library; no stripping or codec pruning.
while IFS= read -r -d '' file; do
    imports_of "$file"
    for import in "${IMPORTS[@]}"; do
        key=${import,,}
        system_import "$key" && continue
        [[ -f $DIST/$import ]] || { echo "Final unresolved import: $file -> $import" >&2; exit 1; }
    done
done < <(find "$DIST" -type f \( -iname '*.exe' -o -iname '*.dll' \) -print0)
rm "$META/last-pe.txt"
if find "$DIST" \( -iname '*python*' -o -iname '*.pyd' -o -iname '*.typelib' -o \
    -iname 'msys-2.0.dll' -o -iname 'cygwin1.dll' \) -print | grep .; then
    echo 'Forbidden build runtime in bundle.' >&2; exit 1
fi

# Native dependency notices, including the common license directory referenced
# by MSYS2 packages whose individual license is stored in /usr/share/licenses.
cp "$ROOT/LICENSE" "$DIST/licenses/Cine-LICENSE"
while IFS= read -r -d '' file; do
    pkg=$(pacman -Qoq "$PREFIX/bin/${file##*/}")
    OWNER[$pkg]=1
done < <(find "$DIST" -maxdepth 1 -type f -iname '*.dll' -print0)
OWNER[mingw-w64-ucrt-x86_64-adwaita-icon-theme]=1
printf 'package\tversion\n' > "$DIST/licenses/native-packages.tsv"
for pkg in "${!OWNER[@]}"; do
    pacman -Q "$pkg" | awk '{print $1 "\t" $2}' >> "$DIST/licenses/native-packages.tsv"
    while IFS= read -r notice; do
        [[ -f $notice ]] || continue
        relative=${notice#*/share/licenses/}
        mkdir -p "$DIST/licenses/native/$(dirname "$relative")"
        cp -L "$notice" "$DIST/licenses/native/$relative"
    done < <(pacman -Qlq "$pkg" | grep '/share/licenses/' || true)
done
if [[ -d /usr/share/licenses/common ]]; then
    cp -rL /usr/share/licenses/common "$DIST/licenses/native/common"
fi
cp "$DIST/licenses/native-packages.tsv" "$META/bundled-native-packages.tsv"

# Cargo metadata contains the entire workspace; traverse only cine-win32's
# resolved graph to copy crate notices and a compact inventory, not GTK metadata.
cat > "$OUT/collect-crate-licenses.ps1" <<'PS'
param([string]$Metadata, [string]$Destination)
$ErrorActionPreference = 'Stop'
$data = Get-Content -LiteralPath $Metadata -Raw | ConvertFrom-Json
$packages = @{}
$nodes = @{}
foreach ($package in $data.packages) { $packages[$package.id] = $package }
foreach ($node in $data.resolve.nodes) { $nodes[$node.id] = $node }
$roots = @($data.packages | Where-Object name -CEQ 'cine-win32')
if ($roots.Count -ne 1) { throw 'Expected one cine-win32 package in cargo metadata' }
$pending = [Collections.Generic.Queue[string]]::new()
$pending.Enqueue($roots[0].id)
$seen = @{}
$inventory = [Collections.Generic.List[string]]::new()
$inventory.Add("crate`tversion`tlicense`tsource")
while ($pending.Count) {
    $id = $pending.Dequeue()
    if ($seen.ContainsKey($id)) { continue }
    $seen[$id] = $true
    $package = $packages[$id]
    if (-not $package) { throw "Missing cargo package: $id" }
    foreach ($dependency in $nodes[$id].deps) { $pending.Enqueue($dependency.pkg) }
    $inventory.Add("$($package.name)`t$($package.version)`t$($package.license)`t$($package.source)")
    $source = Split-Path -Parent $package.manifest_path
    $dest = Join-Path $Destination "crates/$($package.name)-$($package.version)"
    $notices = @(Get-ChildItem -LiteralPath $source -File | Where-Object {
        $_.Name -match '^(LICENSE|LICENCE|COPYING|NOTICE|COPYRIGHT)([._-].*)?$'
    })
    if ($package.license_file) {
        $licenseFile = $package.license_file
        if (-not [IO.Path]::IsPathRooted($licenseFile)) { $licenseFile = Join-Path $source $licenseFile }
        $notices += Get-Item -LiteralPath $licenseFile
    }
    $noticeDirs = @(Get-ChildItem -LiteralPath $source -Directory | Where-Object { $_.Name -match '^licen[sc]es?$' })
    if (-not $notices.Count -and $package.name -in @('winapi-x86_64-pc-windows-gnu', 'winapi-i686-pc-windows-gnu')) {
        # These import-library crates omit LICENSE files from their published
        # include list. The winapi source in the same graph owns their notices.
        $winapi = @($data.packages | Where-Object name -CEQ 'winapi')
        if ($winapi.Count -ne 1 -or $package.license -ne 'MIT/Apache-2.0') { throw 'Unexpected winapi import-library license metadata' }
        $winapiSource = Split-Path -Parent $winapi[0].manifest_path
        $notices = @(Get-ChildItem -LiteralPath $winapiSource -File | Where-Object { $_.Name -match '^LICENSE-(MIT|APACHE)$' })
        if ($notices.Count -ne 2) { throw 'Missing winapi MIT/Apache notices' }
    }
    if ($package.source -and -not $notices.Count -and -not $noticeDirs.Count) {
        throw "No license notices found for external crate $($package.name) $($package.version)"
    }
    if ($notices.Count -or $noticeDirs.Count) {
        New-Item -ItemType Directory -Force $dest | Out-Null
        foreach ($notice in $notices) { Copy-Item -LiteralPath $notice.FullName -Destination $dest -Force }
        foreach ($dir in $noticeDirs) { Copy-Item -LiteralPath $dir.FullName -Destination $dest -Recurse -Force }
    }
}
$inventory | Set-Content -LiteralPath (Join-Path $Destination 'rust-crates.tsv') -Encoding UTF8
PS
powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass \
    -File "$(cygpath -aw "$OUT/collect-crate-licenses.ps1")" \
    -Metadata "$(cygpath -aw "$META/cargo-metadata.json")" \
    -Destination "$(cygpath -aw "$DIST/licenses")"
printf 'Source commit: %s\nTarget: %s\n' "$(git -C "$ROOT" rev-parse HEAD)" "$TARGET" > "$DIST/BUILD.txt"
(
    cd "$DIST"
    find . -type f -print0 | sort -z | xargs -0 sha256sum
) > "$META/bundle-sha256.txt"
printf 'Bundle: %s\nPE files checked: %s\n' "$DIST" "${#SCANNED[@]}"
du -sh "$DIST"
