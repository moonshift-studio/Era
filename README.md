# Era

Era is a Windows Tauri video player built from the `glass-demo` local-glass
pattern. The video fills the app's client area, with a pill-shaped local glass
surface and a transparent, owned controls window overlaid at the bottom. Both
the glass surface and controls window are owned by the player window, keeping
the controls above the glass and the glass above the player when it is focused.
A custom, draggable title bar replaces the
standard Windows frame and provides minimize, maximize/restore, and close
controls. Era uses the shared `glass-ui` components, sibling
`liquid-glass` crate, and **Video Rendering Pipeline** as live path
dependencies.

The WebView presents video pixels, while the Rust media engine handles source
loading, audio output, mute state, playback, and seeking. The two players are
kept in step by the Era controls. WebView2's own decoder determines which
formats can be displayed; the FFmpeg-backed engine handles audio and media
processing.

## Requirements

- Windows 10 (2004+) or Windows 11
- Node.js + npm, Rust with the MSVC toolchain
- The sibling folders `../liquid-glass`, `../glass-ui`, and
  `../Video Rendering Pipeline`
- FFmpeg development libraries and `libclang.dll`; see the pipeline's
  [Windows FFmpeg setup](../Video%20Rendering%20Pipeline/README.md#windows-ffmpeg-setup-recommended)
- A Vulkan runtime is not required by Era; it uses the pipeline's FFmpeg and
  audio features without its standalone Vulkan player.

## Setup and run

```powershell
.\install.ps1
npm run tauri dev
```

Choose a local video with the title-bar or overlay open button. Drag the title
bar to move the window, double-click it to maximize or restore, and drag the
window edges to resize. The overlay provides skip back,
play/pause, skip forward, a timestamp, and a seek bar. Playback uses the
engine's FFmpeg pipeline and audio sink; the WebView renders the picture and
receives the same play, pause, and seek controls.

The source file remains in its selected location. Era grants the Tauri asset
protocol access only to the selected local file.
