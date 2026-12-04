# Era

A liquid-glass video player for Windows, built with Tauri 2, React, and Rust.

Era plays video on a native Vulkan surface while a floating, pill-shaped glass
control bar sits above it in its own transparent window. The frame is replaced
by a custom draggable title bar, and the whole experience is tuned around local
media: folder playlists, remembered audio and subtitle choices, styled
subtitles, frame-accurate seeking, and a live-editable glass material shared
with the rest of the Moonshift glass apps.

## Features

- **Native video playback** — decoded by an FFmpeg-backed engine and presented
  through a Vulkan renderer into a child window under the title bar. The WebView
  never touches video pixels.
- **Liquid-glass controls** — play/pause, ±10 s skip, a seek bar with hover
  thumbnails, volume and mute, track and settings menus, and fullscreen, all on
  a local glass pill that follows the player window.
- **Custom window chrome** — a draggable title bar with open, minimize,
  maximize/restore, and close; edge and corner resize regions; and automatic
  aspect-ratio fitting when a video loads.
- **Folder playlists** — opening a video builds a playlist from its folder.
  Autoplay continues to the next file, and `N` / `P` jump between videos.
- **Audio and subtitle tracks** — switch streams from the quick menu or
  settings. Era remembers your choices per series and re-applies them to similar
  videos, with a one-click "forget" action.
- **Subtitle overlay** — a dedicated transparent window renders text and bitmap
  cues above the video, with configurable font, size, weight, colors,
  background opacity, outline, and vertical position.
- **Seek previews** — hovering the scrubber decodes and shows the frame at that
  position, then hides when the cursor leaves the bar.
- **Live glass tuning** — adjust quality tier, refraction, blur, tint,
  vibrancy, chromatic dispersion, outline, border, and reveal animation from the
  settings window; changes persist through the shared glass broker.
- **Settings window** — a searchable, sidebar-driven window covering Playback,
  Audio & Subtitles, Subtitle Style, and Liquid Glass.
- **Dynamic fullscreen** — hide the title bar while keeping the window at its
  current size and position, so the picture fills the space the frame used.
- **Native keyboard shortcuts** — polled from Rust so they work even when the
  video surface or a child window holds focus.

## How it works

Era is one main window plus several owned overlay windows:

| Window | Role |
| --- | --- |
| `main` | Player window, title bar, and the native Vulkan video surface. |
| `controls` | Transparent, non-focusable glass control bar above the video. |
| `subtitles` | Transparent cue overlay placed above the video, below the controls. |
| `quickmenu` | Transparent popover for playback, playlist, and track menus. |
| `preview` | Transparent seek thumbnail shown above the scrubber. |
| `notifications` | Transient toasts for track changes and errors. |
| `settings` | Full settings window with the glass sidebar. |

The Rust backend owns the media engine, window layout, keyboard polling, and
settings persistence. The React frontend renders the chrome and controls and
talks to the backend through Tauri commands and events. A native size hook
keeps the video surface, controls, subtitles, and overlays locked to the player
window during resizes.

## Requirements

- Windows 10 (2004+) or Windows 11
- Node.js and npm
- Rust with the MSVC toolchain
- A Vulkan-capable GPU and driver
- The sibling folders `../liquid-glass`, `../glass-ui`, and
  `../Video Rendering Pipeline`
- FFmpeg development libraries and `libclang.dll`; see the pipeline's
  [Windows FFmpeg setup](../Video%20Rendering%20Pipeline/README.md#windows-ffmpeg-setup-recommended)

Era uses the media pipeline's FFmpeg, audio, and Vulkan features. A working
FFmpeg install and a Vulkan driver are both required to build and play.

## Setup and run

```powershell
.\install.ps1
npm run tauri dev
```

`install.ps1` checks the toolchain and sibling checkouts, runs `npm install`,
verifies the Rust backend with `cargo check`, and builds the `glass-broker`
trampoline. Pass `-SkipRust` to skip the Rust checks.

Choose a video with the title-bar or overlay open button. Drag the title bar to
move the window, double-click it to maximize or restore, and drag the edges to
resize. The window fits itself to the video's aspect ratio on load.

## Keyboard shortcuts

| Key | Action |
| --- | --- |
| `Space` | Play or pause |
| `Left` / `Right` | Seek back or forward 5 seconds (repeats while held) |
| `,` / `.` | Step back or forward one frame |
| `N` / `P` | Next or previous video in the folder playlist |
| `Esc` | Leave dynamic fullscreen |

Shortcuts are ignored while `Ctrl` or `Alt` is held, and the media keys only
act while the player window is in the foreground.

## Settings and data

Era stores its state in the app data directory for the identifier
`studio.moonshift.era`:

- `settings.json` — playback speed, volume, autoplay, dynamic fullscreen,
  subtitles, and subtitle style.
- `profiles.json` — remembered audio and subtitle choices for matching videos.

Glass material values are persisted separately by the `liquid-glass` broker so
every glass app on the system shares the same look.

The source file stays in its selected location. Era grants the Tauri asset
protocol access only to the selected local file.

## Supported media

The folder playlist recognizes `mp4`, `m4v`, `mov`, `webm`, `mkv`, `avi`,
`mpeg`, `mpg`, and `ts` files. Actual codec support comes from the FFmpeg build
linked through the media pipeline, and playback requires a Vulkan-capable GPU.

## Packaging and releasing

Era ships through the sibling **Deploy** installer, which embeds Era, the
`glass-broker` trampoline, and the FFmpeg runtime DLLs into a single
`Era_<version>_x64-setup.exe`.

```powershell
npm run installer                      # build the setup exe
npm run installer -- -Sign -Manifest   # sign it and write latest.json
npm run installer -- -Publish          # also create the GitHub release (gh)
```

The installer build expects the same FFmpeg environment used to compile Era
(`VCPKG_ROOT`, `PKG_CONFIG_PATH`, `LIBCLANG_PATH`); it resolves the DLLs from
`$VCPKG_ROOT\installed\x64-windows\bin` automatically. Set `DEPLOY_DIR` if the
`deploy` checkout is not a sibling of Era.

### One-time signing setup

From the parent directory of the sibling repos, generate the code-signing
certificate and the updater keypair:

```powershell
powershell -ExecutionPolicy Bypass -File .\deploy\scripts\setup-signing.ps1 -Config .\Era\packaging\app-pack.json
```

Keep the printed password and the generated `packaging\keys` folder backed up
securely. Paste the printed **public** updater key into
`src-tauri/tauri.conf.json` under `plugins.updater.pubkey`, replacing
`REPLACE_WITH_UPDATER_PUBLIC_KEY`.

Add these repository secrets under **Settings > Secrets and variables >
Actions**:

- `TAURI_SIGNING_PRIVATE_KEY` — contents of `packaging\keys\Era-update.key`.
- `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` — the updater key password.
- `WINDOWS_CERT_PFX` — base64-encoded contents of `packaging\keys\Era.pfx`.
- `WINDOWS_CERT_PASSWORD` — the PFX password.

### Publish a version

From a clean Era checkout on a branch tracking its remote:

```powershell
npm run release             # 0.1.0 -> 0.1.1
npm run release -- minor    # 0.1.0 -> 0.2.0
npm run release -- major    # 0.1.0 -> 1.0.0
```

The command checks that the tracked branch matches its remote, that the five
version files agree, and that the updater public key is configured. It bumps
the version, commits, creates an annotated tag, and atomically pushes both the
branch and tag. The tag starts the **Release** workflow, which builds Era and
its FFmpeg dependencies, packages and signs the installer, and publishes the
installer, its signature, and `latest.json` to GitHub Releases.

The workflow checks out `liquid-glass`, `glass-ui`, `moonshift-studio/Photon`
(as `Video Rendering Pipeline`), and `moonshift-studio/Deploy` as siblings, so
those repositories must be reachable by the workflow token. Run
`npm run test:release` to exercise the version/tag logic locally.

## Related repositories

Era is a consumer of the shared Moonshift glass stack:

- [`liquid-glass`](https://github.com/alphamerics/liquid-glass) — the GPU glass
  engine, shader, and session broker.
- [`glass-ui`](https://github.com/alphamerics/glass-ui) — the React glass
  components and the native menu-glass manager.
- **Video Rendering Pipeline** — the FFmpeg/Vulkan media engine used for
  decoding, audio, and presentation.
