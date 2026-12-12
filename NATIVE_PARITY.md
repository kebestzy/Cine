# Native parity contract

User request: preserve Cine GTK appearance and behavior in the Windows native D3D11 frontend. Existing GTK build and installer remain available until parity is verified. Functional coverage below is not a declaration of complete visual parity.

Visual authority: current `src/window.blp`, `style.css`, `playlist.blp`, `history.blp`, `preferences.blp`, `options.blp`, `shortcuts-dialog.blp`, and live GTK captures. Older repository screenshots are secondary references.

## Tested revisions

Latest dialog code: `7398d7797ad7ac0895d9bb366e30865fa9973c56` (`rust-rewrite`). All four workflows succeeded:

- Native/package: https://github.com/kebestzy/Cine/actions/runs/48973313530
- Rust GTK Windows: https://github.com/kebestzy/Cine/actions/runs/48973313515
- Rust Linux checks: https://github.com/kebestzy/Cine/actions/runs/48973313517
- CI: https://github.com/kebestzy/Cine/actions/runs/48973313562

Executable SHA256: `d9458b5b012767124dd0c243f68fbc39b60bcc8c6ea3eef968af91a1ed3bf4b1`. This executable passed **80 focused checks**: 15 visual/input/header checks, 19 dialogs, 12 settings, six color chooser and 28 Options checks, plus four language cases. The visual suite samples 18 line-scroll positions and checks real WindowFromPoint targeting, Tab reveal, caption hit testing, Close reachability, narrow layout and nested chooser return. Normal, scrolled, narrow, Arabic, Options and Add URL captures were inspected. Complete-package acceptance is recorded separately below.

The broader functional and memory baseline is `8ed540381e848405247307a2243f9fa1eb4e1c8a`; all four workflows succeeded:

- Native/package: https://github.com/kebestzy/Cine/actions/runs/48964106618
- Rust GTK Windows: https://github.com/kebestzy/Cine/actions/runs/48964106514
- Rust Linux checks: https://github.com/kebestzy/Cine/actions/runs/48964106517
- CI: https://github.com/kebestzy/Cine/actions/runs/48964106507

The 8ed5403 baseline executable SHA256 is `d4db99da6bababac273f615f82f3492a93f4d7730be2c7a2ea19a3d91f4e447d`. Its complete portable package matches it. The 7398d77 iteration runtime copies the verified base runtime and replaces only the executable; all other 681 files were verified unchanged. Full-package verification is tracked separately below.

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

Latest package: native run `48973313530`, code `7398d77`, outer artifact `16616269365`, size 181,093,861 bytes:

- Outer ZIP SHA256: `49b57618fcf18c5642d5e47dab4e62bdbc3bdc80bacab6bd4b9c803028c08eac` (matches GitHub).
- Portable ZIP SHA256: `c46a9cfbf7dffda9f3dfcd2534b2284da4840cd7b08edf3ad037c966779d4e77`.
- Installer SHA256: `bf482a3f5060f910ab2a6d4a0c2a98a7695de1f3b8affed324edb54a9fb65b38`.
- Outer/inner ZIP CRC, both manifest hashes and all 682 extracted files passed. Packaged EXE SHA256 matches the executable used for the 80 focused checks.
- Unicode relocation with clean system PATH, all ten installer/uninstaller checks, and all six registry preservation checks passed. GTK registrations, Open With values and user choices were retained. Temporary registrations and installation directories were removed; no Cine test processes remained.
- Evidence: `native-48973313530-verification-complete.json`, `native-48973313530-unicode-smoke-result.log`, `native-48973313530-installer-validation/result.json`, `native-48973313530-registry-check.json`, `native-48973313530-cleanup.json`.
- Runtime: `D:/Cine/Cine-Native-48973313530/Cine-Native-Experiment/`. Packages (including the actual portable ZIP): `D:/Cine/artifacts/native-48973313530-packages/`.

Earlier verified baseline, native run `48964106618`, outer artifact size 181,086,954 bytes:

- Outer ZIP SHA256: `6284daa40e2b67569245daa16470f73cc47bbfba736132639ca9ad9eecaeeca7` (matches GitHub).
- Portable ZIP SHA256: `7e4927b68ba1956086eb2ae8ec6498384f4d3a754b83dfd2c3739dd1e75b82e5`.
- Installer SHA256: `e1935bad82e0aa3fe5cb0d1e12ae6a672a0ee19de3775957abfc878f71412ad4`.
- Outer/inner ZIP CRC, both package-manifest hashes, packaged executable identity and relocated Unicode/system-PATH smoke passed.
- All ten disposable Unicode installer/uninstaller checks passed, including independent registration/association and installed system-PATH smoke. All six registry preservation checks passed: GTK ProgID/uninstall registration, Open With entries and user choices were unchanged. Temporary native registration, installation and parent directories were removed.
- Evidence: `native-48964106618-integrity.json`, `native-48964106618-unicode-smoke-result.log`, `native-48964106618-installer-validation/result.json`, `native-48964106618-registry-check.json`, and `native-48964106618-cleanup.json`.

Portable runtime: `D:/Cine/Cine-Native-48964106618/Cine-Native-Experiment/`. Package files: `D:/Cine/artifacts/native-48964106618-packages/`. Native associations use their own CineNative.Video ProgID and installer identity; GTK distribution remains available.

## Dialog appearance follow-up

Built `20df1d7` passed compilation/smoke and the 65 focused functional checks plus four language cases. Its early pointer failure used an offscreen/occluded target; after actual Tab navigation and keeping the disposable test dialog above unrelated windows, built `46ada7f` passes actual swatch hit testing and chooser opening. However, fully and partially scrolled controls visibly overlapped its fixed header; confirmed empty assigned regions and forced redraw did not resolve the overlap. Failed evidence remains at `native-46ada7f-dialog-visual-v5`, `native-46ada7f-dialog-visual-v6` and `native-46ada7f-dialog-scroll-regression`.

Built `7398d77` corrects this with an opaque owner-drawn fixed header sibling, sibling clipping, and Close raised above the header. Transparent header hit testing preserves caption dragging. Fully clipped HWNDs are parked above the parent client; their intended logical rectangles let Tab reveal the correct rows. All 15 visual/input checks now pass, including 18 line-scroll positions and returning from the nested alpha chooser. All 65 focused functional checks and four language cases pass on the same executable. Evidence directories are `native-7398d77-{dialog-visual,dialogs,settings,color,options,languages}`.

The verified refinements address four concrete Blueprint/CSS differences: Add URL shares its HWND title mapping with the painted header; Preferences paints row separators and subdued help and centers switches in full rows; Subtitle Background uses one switch/swatch row while retaining both settings/handlers; button backing follows its body/card surface. Options uses the CSS popover surface, preference card color composites the CSS alpha over the background, and empty text is skipped before GDI. These bounded corrections do not establish complete visual parity.

## Open acceptance work

- Detailed GTK sheet/widget shapes, row spacing/dividers, menu/picker appearance and motion/loading transitions.
- Mixed monitor DPI changes, broader translated layouts, screen reader state/names and physical input gestures. Native HWND semantics alone do not establish accessibility acceptance.
- Resize scheduling remains above the intended budget; do not claim perfect smoothness.
- Broader media, HDR/4K, real remote websites and long-session/preview memory behavior.
- Separate GTK teardown issue: freeing an active renderer before shutdown can produce mpv video-output -15 during close. Playback measurements preceded that teardown. A GTK lifecycle correction remains outstanding and does not affect the native receiver-closure lifecycle.

Keep the native preview and GTK packages independent until these remaining acceptance areas are addressed.
