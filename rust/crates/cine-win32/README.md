# Cine Native experiment

This separate Windows target measures Win32 controls over libmpv's native D3D11
video output. The existing GTK frontend, installer and profile are retained.
It is not the full Cine replacement yet.

Build in GitHub Actions with **Build Native Experiment**. Run the portable
`Cine-Native.exe [media ...]`; no developer runtime installation is required.

Implemented: file dialog and file drop, multiple-file playlist loading, pause,
seek, volume, fullscreen, a translucent owned controls window, keyboard focus
and shortcuts, monitor DPI sizing, asynchronous mpv shutdown. Controls hide
after three seconds of inactivity and remain visible while paused or seeking.

Shortcuts: Ctrl+O opens a file, Space toggles pause, Left/Right seek five seconds,
Up/Down change volume, F11 toggles fullscreen, Escape leaves fullscreen. Native
trackbars retain arrow-key interaction when focused; Tab traverses controls.

The experiment uses `config=no`, disables history/watch-later writes, and never
opens the production Cine settings/history. Default diagnostic log:
`%TEMP%/cine-native-experiment.log`; override with `--log PATH`.
`--exit-after SECONDS` supports measured playback runs. `--smoke-test` creates
windows and mpv, then shuts down and logs `native smoke complete` after channel
closure. This no-media smoke is not a D3D11 playback or overlay assertion.

Not yet migrated: Cine's playlist/history/preferences dialogs, translations,
thumbnail preview, audio/subtitle menus, session/config compatibility, screenshot
UI, and installer integration. Those remain available in the GTK build and
must reach parity before this experiment can replace it.

Acceptance: qualify a release artifact locally with real video, inspect the
translucent overlay, exercise pause/seek/fullscreen/resize/focus/close, and
measure Private Bytes and Working Set separately. Use identical media and
window size for comparisons. A hosted-runner smoke cannot certify hardware
video playback. No full-player RAM claim follows from a minimal prototype.
