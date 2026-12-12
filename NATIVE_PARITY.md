# Native parity contract

User request: preserve Cine GTK appearance and behavior in the Windows native D3D11 frontend. Existing GTK build and installer remain available until parity is verified.

Visual authority: current `src/window.blp`, `style.css`, `playlist.blp`, `history.blp`, `preferences.blp`, `options.blp`, `shortcuts-dialog.blp`, with live GTK v3 captures. Screenshots in the repository predate some controls and are secondary references.

## Acceptance matrix

| Area | Required native behavior | Status |
|---|---|---|
| Video | D3D11 host, hwdec auto, cache 32/16 MiB, safe shutdown | built draft fe0f5fc playback and drain validated |
| Main surface | 800x600 logical default, 332x187 minimum, original icons, black palette, custom header, responsive controls, idle page, time/seek, states | implementing |
| Menus | Open/Add file/folder/URL, add subtitle/audio; app/session menu, tracks, chapters, context | implementing |
| Playlist | search, active row, play, remove, reorder, location, M3U8 export/drop | implementing |
| History | shared locked writer, delayed generation-safe append, date groups, 100/load all, exact remove, confirmed clear | implementing |
| Preferences | all 21 schema keys, existing GSettings namespace, live effects, alpha colors/font/languages/config folder | implementing |
| Options | aspect/crop/rotate/flip/zoom/image/delays/speed and resets | implementing |
| Session/config | existing paths, mpv.conf/input.conf, M3U8, watch-later ownership, restore/save/clear | implementing |
| Input | app accelerators, mpv key forwarding, hold Space, delayed single/double click, wheel, focus-safe editing | implementing |
| Other playback | screenshots, URL/yt-dlp, multiwindow, inhibit, audio-only/loading/feedback | implementing |
| Preview | local second paused D3D11 core, latest seek, timestamp/chapter, idle release | implementing |
| Languages | existing translation catalogs and RTL layout | implementing |
| Distribution | self-contained ZIP + installer, original assets/licenses, Unicode clean-PATH relocation | fe0f5fc ZIP/installer hashes, relocation, install/uninstall validated |
| Acceptance | same-media RAM, built screenshots, narrow/wide/DPI, dialogs and persistence regression | pending |

## Shared implementation rules

The native UI does not load GTK/Adwaita. Software control painting must preserve the GPU video path. GLib/GIO may be reused for the existing settings namespace without initializing GTK. The native experiment remains isolated by default during development; explicit profile selection controls compatibility testing. History mutations use one shared Rust writer with the same lock protocol as GTK. Keep the video HWND until mpv receiver closure and drain accepted history writes. No developer toolchain installation locally; compile/test/package in GitHub Actions.

## Settings inventory

`open-new-windows`, `normalize-volume`, `subtitle-font`, `subtitle-scale`, `subtitle-languages`, `audio-languages`, `graphics-offload`, `hwdec`, `save-video-position`, `subtitle-color`, `subtitle-bg`, `subtitle-bg-color`, `volume`, `show-remaining`, `thumbnail-preview`, `save-session`, `is-maximized`, `left-click`, `right-click`, `loop-state`, `auto-window-resize`.

## Built draft evidence (fe0f5fc)

GitHub Actions native run `48947733685`, Rust GTK run `48947733900`, Linux check `48947733776`, and CI `48947733874` all succeeded. Downloaded portable and independent installer passed archive CRC and SHA256 checks. This establishes a runnable parity draft, not visual parity acceptance.

Local evidence is retained outside the repository under `D:/Cine/artifacts/`:

- `native-fe0f5fc-features/result.json`: custom aspect 1.85 survives Options close; live hwdec disable/re-enable retains custom `d3d11va,auto`; user input.conf, bracket speed, Space hold/focus release, screenshots, session export, malformed-history preservation, rapid load history identity/title, drained close passed.
- `native-fe0f5fc-keyboard/result.json`: volume/Escape, fullscreen restoration including borderless client, host Alt+F4 drain passed.
- `native-fe0f5fc-instance/result.json`: sandboxed persistent keyfile settings, relative-path forwarding with open-new-windows=false, explicit --new-window, volume restart persistence and window drain passed. Established user settings were not used.
- `native-fe0f5fc-installer/result.json`: temporary Unicode installation, independent registration/Open With, clean-PATH smoke, uninstall cleanup and retained GTK ProgID passed.
- `native-fe0f5fc-dialogs/`: seven dialogs kept playback event delivery and restored the owner. URL automation was subsequently corrected to use Unicode WM_SETTEXT/WM_GETTEXT; all URL checks passed on 445ccb4 and f23c376.
- `ram-native-parity-fe0f5fc.json`: playback/hardware decode/pause/seek/drag/volume/fullscreen/resize passed; overlay restoration after minimize failed. Memory samples used 800x450 after startup auto-resize, so the 98.4 MiB private result is not a matched 900x600 comparison.

## Built visual follow-up (f23c376)

All four workflows succeeded for `f23c376`, including native run `48952249884`. Full portable and independent installer passed CRC/SHA256 verification. The separately downloaded executable matched the expected artifact and was exercised with the previously verified runtime bundle.

- `native-f23c376-dialogs/result.json`: all seven modal event/owner checks, Unicode/blank/nonblank URL checks, and drained shutdown passed.
- `native-f23c376-languages/result.json`: Indonesian `Buka`, Arabic translated Open with mirrored header geometry, and `zz:id` catalog fallback passed; every process drained. Screenshots cover idle and Preferences. This does not establish all RTL dialogs or mixed-DPI acceptance.
- Screenshots now show a single custom dialog header, matching preference-card label backgrounds, dark combo fields, explicit Segoe UI Semibold, and transparent black gradients above D3D11 video. The scrim uploads only its UI gradient bitmap; it never reads video pixels.
- Corrected post-load placement on 445ccb4 produced 900x600 outer-window medians of 99.3 MiB private / 105.0 MiB working set for the 360p media, and 194.2 / 150.3 MiB for synthetic 1080p. The same-media GTK 360p baseline was 282.3 / 299.3 MiB. These measurements precede the scrim and latest feature corrections and need repetition on the final build.

Follow-up source corrections remove blanket preference reapplication, persist committed settings immediately, complete initial subtitle-background styling, preserve explicit New Window session semantics, enable/disable restoration after explicit Save/Clear, and give thumbnails hardware policy, URI normalization and unchanged-target deduplication. These corrections require their own successful build and runtime acceptance. Narrow seek-thumb painting also needs a new capture after deferred redraw changes.

Follow-up build `6454fd7` (native run `48954343642`, all four workflows green) passed all 17 feature checks, including the newly reproduced loop/subtitle-scale preservation regression. Seven dialogs and Unicode URL checks passed again; the narrow seek thumb now retains its circular custom rendering. A sandbox file-URI thumbnail was visible at the intended size, released its HWND after idle teardown, recreated, and drained on owner close. The session test then reproduced a separate issue: closing an explicit empty new window overwrote the saved session. The next correction retains explicit saved-session ownership and writes watch-later only for that same playlist or the save-position preference, matching Python GTK. New Window also retains an explicitly selected file profile. These source corrections need a new build.

The next source revision also adds an opacity slider to the existing system RGB chooser, preserving Cancel and the full #AARRGGBB value. It does not establish GTK color-dialog visual parity. Detailed GTK sheet/widget appearance, menu styling, transitions, mixed DPI and accessibility still require acceptance. An earlier successful minimal-native benchmark is not a full-player guarantee.

Additional source follow-up adds dark owner-drawn HMENU item interiors for main/track/chapter/add/context menus, retaining native keyboard tracking, string-based accessibility, checked/disabled state and command dispatch after borrows are released. Window message routing recognizes registered menu item tokens before borrowing application state. Windows still supplies the outer menu frame/shadow. While a modal is active, feedback/hover/thumbnail popups are dismissed and layout does not raise overlays above it. LANGUAGE fallback direction now follows the first available catalog, including `zz:ar`. These changes await their own built acceptance.

## Session and chooser follow-up

Built `48a9774` passed thumbnail lifecycle, Save/New Window/restore/Clear, and immediate preference persistence. The close log confirms `save-position-on-quit=yes`, `write-watch-later-config`, and successful state saving before worker teardown. The test originally assumed that mpv's config directory also relocates its state directory; the shared-profile test now sets an explicit sandbox watch-later directory. Isolated native profiles additionally set and enforce their own watch-later directory so they cannot modify global mpv resume state.

The system color chooser can report an original child extending beyond its initial client width. The opacity extension measured that minimum but failed to include it in the requested width, causing immediate cancellation. The corrected width includes the measured minimum before applying the work-area limit. This correction still needs built chooser acceptance.

The first built dark-menu run (`545bb43`) crashed during item drawing. A direct Windows API probe reproduced the access violation when `DrawTextW` receives the dangling sentinel pointer of an empty UTF-16 vector, even with a zero length. Menu drawing now skips empty label/shortcut vectors before calling GDI. This requires new built menu acceptance; the prior green build alone did not expose it.

## Runtime coverage after session/menu integration

- `native-545bb43-session-preview/result.json`: all 11 sandbox checks passed, including retained session ownership, thumbnail teardown/recreation, close with a live preview, immediate preference persistence, and watch-later written before teardown.
- `native-545bb43-languages/result.json`: Indonesian, Arabic, `zz:id`, and `zz:ar` translation/direction checks passed with drained shutdown.
- `native-eb7031f-color/result.json`: all six opacity acceptance/cancel/reopen/drain checks passed. The chooser still has Windows system RGB visuals.
- `native-eb7031f-settings/result.json`: 12 checks passed for loudness normalization, alpha subtitle color, font/scale, complete background/outline state, preferred languages, preserved Graphics Offload value, remaining-time preference and shutdown.
- `native-eb7031f-history-regression/result.json` reproduced a covered Load All button and reappearing suppressed duplicate. Source follow-up reserves a footer, hides the list behind its empty/loading state, and removes earlier same-day/path records through the serialized shared writer. Its insertion-order boundary preserves subsequent appends, other days, unrelated and malformed bytes; a core regression covers those guarantees. This follow-up awaits a built run.

- `native-eb7031f-playlist/result.json`: all nine search, stable duplicate identity, reorder, drag, live update, play/remove and shutdown checks passed.
- `native-a0a163d-history/result.json`: all six checks passed, including mouse activation of Load All and suppressed duplicates remaining removed after reopening; malformed bytes survived.
- `native-a0a163d-menus/result.json`: all nine checks passed for native strings/shortcuts, playback advancement and title delivery during tracking, popup lifetime, keyboard Preferences, selected audio, nested Add/cancel and drained close. The test now checks actual IPC and owner title delivery: periodic playback reports are intentionally skipped while a modal is active.
- `native-a0a163d-dialogs/result.json`: all 19 checks passed. Each modal received a distinct live volume change from mpv, confirming UI event delivery independently of log frequency; Unicode and blank URL validation passed.
- `ram-native-a0a163d-360p-fixed900.json`: all playback/window/input/drain checks passed at 900x600; final-five median 99.4 MiB Private Bytes / 108.1 MiB Working Set, hardware decoder `d3d11va`. This covers the 360p fixture only.

## Track, edition and URL follow-up

Source comparison against Python GTK found subtitle selection retaining hidden subtitles, URL input forwarding bare hostnames as local filenames, and missing multi-edition MKV selection. The next correction restores subtitle visibility and the external-subtitle reselection workaround, normalizes accepted URL input using mpv's supported protocols while retaining Windows paths, and adds checked edition choices alongside chapters. Add URL also uses its own title/action text. URL normalization has a regression for Unicode, custom protocols, hostname ports, blank input and Windows/UNC paths. These changes need a built runtime test.

## Movement follow-up

The a0a163d 240-step synthetic harness found 1 move step and 237 resize steps late by more than 16.7 ms; resize took 5.162 seconds for the intended four-second schedule. This measures MoveWindow scheduling, not presented frame rate. Full layout was being repeated on every move, including hiding/showing every control. The next source correction moves the existing popup surfaces on WM_MOVE, avoids redundant control movement, and changes row visibility only when membership changes. Its effect requires a new built benchmark and playback/window regression.

Built 761b72b passed 16 real subtitle/edition/chapter/URL checks against a generated two-edition Matroska and an external SRT. A separate localhost test passed direct HTTP playback, bundled yt-dlp HTML extraction, resolved stream identity and shutdown (five checks); this does not establish compatibility with every remote website. Built 6a106a8 reduced move CPU from 3.922 to 1.062 seconds with zero late steps. Resize improved from 5.162 to 4.238 seconds but still missed the intended schedule in 176 steps. The next small correction stops requesting synchronous host repaint inside its borrowed WM_SIZE layout; video surface dimensions still update immediately. It needs built acceptance.

## Playlist boundary follow-up

Python GTK enables both Previous and Next at playlist boundaries when playlist looping is active. Native was still disabling them at those boundaries. The source correction includes the effective loop policy in enabled state; a runtime regression will check the first/last controls, actual wrap in both directions, and restoration of the nonlooping boundary state.

## Source discrepancies to track

GTK GraphicsOffload currently has no widget to affect; preserve its value. GTK edition/chapter selection callbacks and some shortcut help actions have gaps. Native should expose useful effective state rather than copy dormant callbacks. Actual font metrics, mixed DPI, RTL and accessibility need built acceptance; they cannot be certified from source comparison.
