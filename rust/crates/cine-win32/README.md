# Cine Native parity development

This separate Windows frontend uses Win32 controls and libmpv's native D3D11
video output. The established GTK application and installer remain available
while native visual and behavior parity is validated. See [NATIVE_PARITY.md](../../../NATIVE_PARITY.md)
for the acceptance matrix.

Build through GitHub Actions **Build Native Experiment**. The workflow assembles
an independent portable ZIP and a per-user `CineNativeSetup` installer, including
libmpv's recursive runtime dependencies, original Cine icons, translation
catalogs, GSettings schema, fontconfig configuration, and verified yt-dlp helper.
No local development toolchain is required to use the package.

The current implementation includes custom Cine header and playback controls,
a volume popover, playlist search/reorder/export, history, preferences, playback
options, tracks/chapters/editions, URL opening, shortcuts, session/config compatibility,
local seek previews, playback feedback, and gettext/RTL support. Built revision
`8ed5403` passed 155 functional checks, four language cases, matched-media playback
and memory checks, and complete portable/installer verification. Dialog revision
`7398d77` passed 80 focused visual/input/functional checks, four language cases,
and complete portable/installer verification; the report records evidence and
scope for both revisions. Detailed GTK
visual, motion, mixed-DPI and accessibility acceptance remains incomplete;
native Windows menus and pickers still differ visually from GTK.

Run `Cine-Native.exe [media ...]`. Development runs use an explicit in-memory
GSettings backend and a separate temporary file profile by default. Use
`--profile PATH` for a repeatable isolated file profile. Existing Cine settings
and files are used only with `--use-cine-profile`; combining it with `--profile`
overrides the files directory while retaining the shared settings namespace.
`--new-window` bypasses shared-profile file-open forwarding.

`mpv.conf`, `input.conf`, session M3U8, watch-later and JSONL history live in the
selected profile. History writes are serialized through the shared locked Rust
service; mpv's own history writer stays disabled. Video and preview host windows
remain alive through worker teardown and accepted history writes drain on close.

Common shortcuts: Ctrl+O opens files, Ctrl+Shift+O adds files, Ctrl+F opens a
folder, Ctrl+Shift+I adds a folder, Ctrl+U opens a URL, Ctrl+P opens the playlist,
Ctrl+H opens history, Ctrl+, opens preferences, F11 toggles fullscreen, and
Escape exits fullscreen or dismisses a popover. Space toggles playback when the
video has focus; holding it temporarily doubles speed. Focused standard controls
retain their keyboard interaction and Tab traverses visible enabled controls.

Diagnostics default to `%TEMP%/cine-native-experiment.log`; override with
`--log PATH`. `--exit-after SECONDS` bounds measured runs. `--smoke-test` creates
windows and mpv, then closes and logs `native smoke complete` after channel
closure. A no-media hosted-runner smoke does not validate hardware playback.

Acceptance requires actual video and matching-media comparisons, screenshots of
main/dialog surfaces at multiple sizes, settings and persistence regression,
keyboard/mouse/focus checks, preview shutdown, and separate installer validation.
Measure Private Bytes and Working Set separately. Earlier minimal-prototype RAM
results do not establish full-player memory usage.
