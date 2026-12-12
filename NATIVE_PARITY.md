# Native parity contract

User request: preserve Cine GTK appearance and behavior in the Windows native D3D11 frontend. Existing GTK build and installer remain available until parity is verified. Functional coverage below is not a declaration of complete visual parity.

Visual authority: current `src/window.blp`, `style.css`, `playlist.blp`, `history.blp`, `preferences.blp`, `options.blp`, `shortcuts-dialog.blp`, and live GTK captures. Older repository screenshots are secondary references.

## Tested revision

Code: `8ed540381e848405247307a2243f9fa1eb4e1c8a` (`rust-rewrite`). All four workflows succeeded:

- Native/package: https://github.com/kebestzy/Cine/actions/runs/48964106618
- Rust GTK Windows: https://github.com/kebestzy/Cine/actions/runs/48964106514
- Rust Linux checks: https://github.com/kebestzy/Cine/actions/runs/48964106517
- CI: https://github.com/kebestzy/Cine/actions/runs/48964106507

The runtime executable SHA256 is `d4db99da6bababac273f615f82f3492a93f4d7730be2c7a2ea19a3d91f4e447d`. The executable in the complete portable package matches it. Iteration runtimes were assembled from a previously verified runtime bundle; full-package verification is tracked separately below.

## Acceptance matrix

| Area | Required behavior | Built evidence and remaining limits |
|---|---|---|
| Video | D3D11 host, hwdec auto, cache 32/16 MiB, safe shutdown | Both 360p and synthetic 1080p playback/input/window/drain suites pass; broader codecs/HDR/4K remain untested |
| Main surface | 800x600 logical default, 332x187 minimum, original assets, black palette, responsive controls, idle/time/seek/states | Built captures and window behavior pass; exact GTK geometry, motion and mixed DPI remain open |
| Menus | Open/Add file/folder/URL, external tracks, session, tracks/chapters/editions/context | Nine popup tests pass; OS supplies external menu frame/shadow |
| Playlist | Search, stable active row identity, play/remove/reorder/drag, location/export, loop boundaries | 14 checks pass including actual Previous/Next wrap in both directions |
| History | Locked writer, safe load identity, grouped dates, 100/load all, remove/clear | Six checks pass including mouse Load All, suppressed duplicate removal and malformed-byte retention |
| Preferences | All 21 schema keys, existing namespace, immediate committed effects, color/font/languages/config | 12 settings and six opacity chooser checks pass; system pickers retain Windows visuals; Graphics Offload remains dormant |
| Options | Aspect/crop/rotate/flip/zoom/image/delays/speed/reset | 28 checks pass including unrelated filter preservation, live numeric values, reset and invalid NaN rejection |
| Session/config | mpv.conf/input.conf, playlist save/clear/restore, watch-later ownership | 17 feature and 11 session/preview checks pass with sandboxed settings/state |
| Input | Accelerators, mpv forwarding, Space hold, clicks/wheel, focus-safe editing | Five keyboard and broader feature/window checks pass; broader physical gesture and accessibility acceptance remains |
| Other playback | Screenshot, URL/yt-dlp, multiwindow, inhibit, audio/loading/feedback | Features and seven instance checks pass; direct HTTP/yt-dlp covered on 8ed5403 as described below |
| Preview | Local second paused D3D11 core, latest seek, timestamp/chapter, idle release | Session/preview lifecycle checks pass including URI, idle release/recreation and owner drain |
| Languages | Existing catalogs, usable catalog fallback and RTL | Indonesian, Arabic, zz:id and zz:ar checks pass; exhaustive translated layouts remain unverified |
| Distribution | Self-contained ZIP and independent per-user installer, assets/licenses, Unicode/system-PATH relocation | Full-package CRC/SHA256/manifests, relocated smoke and disposable installer/uninstaller/preservation checks pass |
| Visual acceptance | Match GTK sheets/widgets, motion, narrow/wide, mixed DPI, keyboard/accessibility | Incomplete; native remains a separate preview |

## Shared implementation rules

The native UI does not initialize GTK/Adwaita. GDI/GDI+ paints controls and a separate layered scrim containing only gradient pixels; video stays on the D3D11 path without CPU video copies/readback. GLib/GIO/gettext support existing settings/catalogs. Use the GNU Windows locale wrapper for message locale and UCRT numeric category 4 set to C.

Native is isolated by default. `--profile PATH` selects its file profile; `--use-cine-profile` explicitly enables the shared GTK profile/settings. Shared tests use a sandbox keyfile backend. Isolated profiles enforce their own watch-later directory before and after config loading; mpv's state directory does not automatically follow config-dir.

History mutations are serialized and locked. RemoveVisible removes earlier same-day/path suppressed records through the selected insertion-order boundary while preserving subsequent appends, other records, malformed data and original bytes. Native uses the shared Rust writer; further GTK adapter consolidation remains separate work.

Keep main and preview HWNDs until the mpv receiver closes after worker teardown, and drain accepted history writes. Release application/dialog borrows before nested menus, pickers, dialogs or synchronous custom painting. Build/test/package in Actions; no local development toolchain installation.

## Runtime evidence on 8ed5403

Evidence is retained outside the repository at `D:/Cine/artifacts/`. Each following directory contains `result.json` and relevant logs/captures:

| Directory prefix native-8ed5403- | Checks | Coverage |
|---|---:|---|
| playlist | 14 | Search, duplicate identity, reorder/drag, live updates, play/remove, loop boundary state/wrap |
| options | 28 | Aspect/crop, rotation, flip shaders, unrelated filters, live numeric controls and resets |
| features | 17 | Custom config, untouched loop/sub-scale/hwdec, input, screenshot, saved session/history, drain |
| keyboard | 5 | Volume/Escape, fullscreen borderless restoration, host Alt+F4 |
| session-preview | 11 | Explicit session ownership, sandbox watch-later, thumbnail lifecycle, immediate persistence |
| instance | 7 | Relative-path forwarding, explicit new windows, profile retention, restart persistence |
| dialogs | 19 | Seven modals, owner restoration, live UI events, Unicode/blank URL validation, drain |
| menus | 9 | Native strings/shortcuts, playback/title delivery while tracking, keyboard and nested Add/cancel |
| history | 6 | Pointer Load All, 106 rows, removed duplicate stays gone, malformed bytes, drain |
| color | 6 | Alpha/RGB acceptance, reopen, Cancel retention, drain |
| settings | 12 | Normalize, subtitle color/font/scale/background, languages, dormant offload persistence, time display |
| languages | Four language cases | id/ar/zz:id/zz:ar translation, direction and drain |

Popup/modal event tests inspect actual IPC playback/title or distinct live volume delivery. Periodic diagnostic reports intentionally pause during modals and are not valid evidence of a stalled event pump.

Options tests use effective mpv semantics: flips use Cine GLSL shaders, and the original aspect reset `no` reads back as -2. Child edit text is read through WM_GETTEXT. These are harness considerations, not application defects.

On both `761b72b` and `8ed5403`, the tracks/URL suite passed 16 checks using a genuine generated two-edition Matroska and external SRT: hidden-subtitle selection becomes visible, external subtitle reselection works, edition/chapter choices reflect state, and Open/Add URL normalize supported protocols, bare addresses and Windows paths correctly. The HTTP suite passed five localhost direct HTTP/bundled yt-dlp HTML extraction/resolved-stream/drain checks under system-only PATH. Latest exact-package evidence is `native-8ed5403-tracks-url/result.json` and `native-8ed5403-http/result.json`. This does not establish support for every remote site. mpv may canonicalize a file URI to a Windows path and wrap extracted streams in EDL.

## Matched memory and window behavior

On Windows 11, AMD integrated Radeon driver 31.0.21924.4004, same media and 900x600 outer window: 12 samples at two-second intervals, median of final five before interaction. Private Bytes and Working Set are distinct metrics; Working Set is not Task Manager Private Working Set. No working-set trimming was performed.

| Media / frontend | Private Bytes MiB | Working Set MiB | Decoder |
|---|---:|---:|---|
| 360p GTK v3 baseline | 282.3 | 299.3 | d3d11va-copy |
| 360p native 8ed5403 | 99.4 | 107.8 | d3d11va |
| Synthetic 1080p GTK v3 | 457.5 | 355.7 | d3d11va-copy |
| Synthetic 1080p native 8ed5403 | 168.4 | 117.8 | d3d11va |

Both latest native runs passed advancing playback, pause, keyboard/slider seek, paused drag, volume, fullscreen/rect restoration, resize, overlay movement/minimize/restore and drained shutdown (exit 0). Evidence: `ram-native-8ed5403-{360p,1080p}-fixed900.json`, corresponding logs/captures. GTK references: `ram-gtk-parity-baseline` and `ram-gtk-1080p-fixed900`.

The 1080p input is synthetic H.264 testsrc2, not a real film/HDR/4K test. Viewport area and decoder paths differ between frontends, and tests were not on an exclusive machine. PotPlayer was not measured. These results cover this tested native implementation and fixtures, not complete GTK parity or every format/device.

## Movement and resize

`bench_native_movement.py` schedules 240 MoveWindow steps over four seconds at nominal 60 Hz. Late means more than 16.7 ms behind schedule; this is not presented video FPS.

| Revision | Move elapsed s / late / CPU s | Resize elapsed s / late / CPU s |
|---|---|---|
| a0a163d | 4.000 / 1 / 3.922 | 5.162 / 237 / 4.484 |
| 6a106a8 | 4.001 / 0 / 1.062 | 4.238 / 176 / 3.938 |
| f9a3425 | 4.000 / 0 / 1.031 | 4.093 / 182 / 3.828 |
| 8ed5403 | 4.000 / 0 / 0.906 | 4.132 / 232 / 3.375 |

WM_MOVE now relocates existing surfaces without rebuilding control layout, unchanged child geometry is skipped, row visibility changes only when needed, and host resize avoids synchronous repaint under the App borrow. Resize still misses the intended schedule on many steps. Its broad playback/window checks and movement clean exit passed; the synthetic resize schedule still misses the budget.

## Complete package verification

Native run `48964106618`, outer artifact size 181,086,954 bytes:

- Outer ZIP SHA256: `6284daa40e2b67569245daa16470f73cc47bbfba736132639ca9ad9eecaeeca7` (matches GitHub).
- Portable ZIP SHA256: `7e4927b68ba1956086eb2ae8ec6498384f4d3a754b83dfd2c3739dd1e75b82e5`.
- Installer SHA256: `e1935bad82e0aa3fe5cb0d1e12ae6a672a0ee19de3775957abfc878f71412ad4`.
- Outer/inner ZIP CRC, both package-manifest hashes, packaged executable identity and relocated Unicode/system-PATH smoke passed.
- All ten disposable Unicode installer/uninstaller checks passed, including independent registration/association and installed system-PATH smoke. All six registry preservation checks passed: GTK ProgID/uninstall registration, Open With entries and user choices were unchanged. Temporary native registration, installation and parent directories were removed.
- Evidence: `native-48964106618-integrity.json`, `native-48964106618-unicode-smoke-result.log`, `native-48964106618-installer-validation/result.json`, `native-48964106618-registry-check.json`, and `native-48964106618-cleanup.json`.

Portable runtime: `D:/Cine/Cine-Native-48964106618/Cine-Native-Experiment/`. Package files: `D:/Cine/artifacts/native-48964106618-packages/`. Native associations use their own CineNative.Video ProgID and installer identity; GTK distribution remains available.

## Dialog appearance follow-up

Built `20df1d7` (native run `48967217859`) passed compilation/smoke and 19 dialog, 12 settings, six color and 28 Options checks, plus four language cases. The focused pointer test was subsequently corrected to use actual Tab navigation and keep its disposable dialog above unrelated desktop windows: earlier taskbar/Chrome hits were harness conditions, not established application pointer defects. Built `46ada7f` (native run `48968820149`, executable SHA256 `f1f1486211e67274d9d287e946fa612e814ad0cdd82318bd190e1578c27e2f4c`) passes the corrected actual WindowFromPoint swatch check and chooser opening. Ten of eleven visual checks pass, but scrolled Subtitle Color controls still paint across the fixed header. Empty assigned regions were confirmed and a full redraw did not resolve the visible overlap. Evidence: `native-46ada7f-dialog-visual-v5` and `native-46ada7f-dialog-visual-v6`; these are not fully passing results.

The next correction parks fully clipped HWNDs above the parent client while retaining visibility/tab stops and their intended logical layout rectangles. Focus reveal uses those intended rectangles so keyboard navigation can scroll back correctly. An extended regression on `46ada7f` also confirms partially clipped help can overlap the header; therefore a fixed opaque owner-drawn header sibling and sibling clipping enforce the body boundary, with Close raised above it and transparent header hit testing preserving caption dragging. These source corrections await built visual/keyboard regressions.

A bounded comparison of current Blueprint/CSS and built captures identified and corrected four concrete differences: Add URL now shares the actual HWND title mapping with its painted header; Preferences paints row separators and subdued help, centering switches in complete rows; Subtitle Background uses one switch/swatch row while retaining both settings and handlers; dialog button backing follows its actual body/card surface instead of leaving popover-colored rectangles. Options uses the CSS popover surface, and preference card color composites the CSS alpha over the window background. Empty text painting is also skipped before GDI. These source changes need a successful build and focused dialog/settings/color/language acceptance before they are considered validated.

## Open acceptance work

- Detailed GTK sheet/widget shapes, row spacing/dividers, menu/picker appearance and motion/loading transitions.
- Mixed monitor DPI changes, broader translated layouts, screen reader state/names and physical input gestures. Native HWND semantics alone do not establish accessibility acceptance.
- Resize scheduling remains above the intended budget; do not claim perfect smoothness.
- Broader media, HDR/4K, real remote websites and long-session/preview memory behavior.
- Separate GTK teardown issue: freeing an active renderer before shutdown can produce mpv video-output -15 during close. Playback measurements preceded that teardown. A GTK lifecycle correction remains outstanding and does not affect the native receiver-closure lifecycle.

Keep the native preview and GTK packages independent until these remaining acceptance areas are addressed.
