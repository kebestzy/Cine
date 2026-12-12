# Native parity contract

User request: preserve Cine GTK appearance and behavior in the Windows native D3D11 frontend. Existing GTK build and installer remain available until parity is verified.

Visual authority: current `src/window.blp`, `style.css`, `playlist.blp`, `history.blp`, `preferences.blp`, `options.blp`, `shortcuts-dialog.blp`, with live GTK v3 captures. Screenshots in the repository predate some controls and are secondary references.

## Acceptance matrix

| Area | Required native behavior | Status |
|---|---|---|
| Video | D3D11 host, hwdec auto, cache 32/16 MiB, safe shutdown | validated experiment |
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
| Distribution | self-contained ZIP + installer, original assets/licenses, Unicode clean-PATH relocation | implementing |
| Acceptance | same-media RAM, built screenshots, narrow/wide/DPI, dialogs and persistence regression | pending |

## Shared implementation rules

The native UI does not load GTK/Adwaita. Software control painting must preserve the GPU video path. GLib/GIO may be reused for the existing settings namespace without initializing GTK. The native experiment remains isolated by default during development; explicit profile selection controls compatibility testing. History mutations use one shared Rust writer with the same lock protocol as GTK. Keep the video HWND until mpv receiver closure and drain accepted history writes. No developer toolchain installation locally; compile/test/package in GitHub Actions.

## Settings inventory

`open-new-windows`, `normalize-volume`, `subtitle-font`, `subtitle-scale`, `subtitle-languages`, `audio-languages`, `graphics-offload`, `hwdec`, `save-video-position`, `subtitle-color`, `subtitle-bg`, `subtitle-bg-color`, `volume`, `show-remaining`, `thumbnail-preview`, `save-session`, `is-maximized`, `left-click`, `right-click`, `loop-state`, `auto-window-resize`.

## Source discrepancies to track

GTK GraphicsOffload currently has no widget to affect; preserve its value. GTK edition/chapter selection callbacks and some shortcut help actions have gaps. Native should expose useful effective state rather than copy dormant callbacks. Actual font metrics, mixed DPI, RTL and accessibility need built acceptance; they cannot be certified from source comparison.
