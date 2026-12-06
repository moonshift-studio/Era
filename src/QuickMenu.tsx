import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Dropdown, type DropdownEntry } from "glass-ui";

const SPEEDS = [0.5, 0.75, 1, 1.25, 1.5, 2];
const PANEL_WIDTH = 260;
const PAD = 0;

interface Track {
  index: number;
  codec: string | null;
  language: string | null;
  title: string | null;
  selected: boolean;
}

interface TrackList {
  audio: Track[];
  subtitles: Track[];
  subtitles_enabled: boolean;
}

interface AppSettings {
  playback_speed: number;
  dynamic_fullscreen: boolean;
  subtitles_enabled: boolean;
  autoplay: boolean;
}

interface PlaylistView {
  items: Array<{ path: string; name: string }>;
  index: number;
}

const PLAYLIST_WINDOW = 12;

type MenuKind = "settings" | "language";
type MediaKind = "video" | "audio" | "image";

function trackLabel(track: Track): string {
  const base = track.title || track.language || track.codec || `Track ${track.index + 1}`;
  return track.title && track.language ? `${base} (${track.language})` : base;
}

function report(reason: unknown) {
  console.error("Quick menu action failed:", reason);
}

/** A window of the playlist around the current video, so long folders stay usable. */
function playlistEntries(playlist: PlaylistView): DropdownEntry[] {
  const start = Math.max(
    0,
    Math.min(playlist.index - Math.floor(PLAYLIST_WINDOW / 2), playlist.items.length - PLAYLIST_WINDOW),
  );
  return playlist.items.slice(start, start + PLAYLIST_WINDOW).map((item, offset) => ({
    type: "item" as const,
    id: `playlist-${start + offset}`,
    label: item.name,
    checked: start + offset === playlist.index,
    onSelect: () => {
      void invoke("play_playlist_item", { index: start + offset }).catch(report);
    },
  }));
}

/** Quick-settings popover shown in its own transparent window above the controls. */
export function QuickMenu() {
  const [kind, setKind] = useState<MenuKind | null>(null);
  const [mediaKind, setMediaKind] = useState<MediaKind>("video");
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [tracks, setTracks] = useState<TrackList | null>(null);
  const [playlist, setPlaylist] = useState<PlaylistView>({ items: [], index: 0 });
  const panelRef = useRef<HTMLDivElement>(null);
  const readyRef = useRef(false);

  const close = useCallback(() => {
    readyRef.current = false;
    void invoke("hide_quick_menu").catch(report);
  }, []);

  useEffect(() => {
    document.documentElement.classList.add("overlay-window");
    let disposed = false;
    const disposers: Array<() => void> = [];
    const track = (dispose: () => void) => (disposed ? dispose() : disposers.push(dispose));

    void listen<MenuKind>("quickmenu:open", async (event) => {
      readyRef.current = false;
      try {
        setMediaKind(await invoke<MediaKind>("get_media_kind"));
        if (event.payload === "language") {
          setTracks(await invoke<TrackList>("get_tracks"));
        } else {
          setSettings(await invoke<AppSettings>("get_settings"));
          setPlaylist(await invoke<PlaylistView>("get_playlist"));
        }
        setKind(event.payload);
      } catch (reason) {
        report(reason);
        return;
      }
      // Wait for the new content to render before measuring it.
      requestAnimationFrame(() => requestAnimationFrame(place));
    }).then(track);
    void getCurrentWindow()
      .onFocusChanged(({ payload: focused }) => {
        if (!focused) {
          close();
        }
      })
      .then(track);

    return () => {
      disposed = true;
      disposers.forEach((dispose) => dispose());
      document.documentElement.classList.remove("overlay-window");
    };
  }, [close]);

  function place() {
    const panel = panelRef.current;
    if (!panel) {
      return;
    }
    readyRef.current = true;
    void invoke("show_quick_menu", { width: PANEL_WIDTH, height: panel.offsetHeight }).catch(report);
  }

  // Drill-down menus change height; keep the window fitted and bottom-anchored.
  useLayoutEffect(() => {
    const panel = panelRef.current;
    if (!panel) {
      return;
    }
    const observer = new ResizeObserver(() => {
      if (readyRef.current) {
        place();
      }
    });
    observer.observe(panel);
    return () => observer.disconnect();
  }, [kind]);

  let items: DropdownEntry[] = [];
  if (kind === "settings" && settings) {
    const autoplayLabel =
      mediaKind === "audio" ? "Autoplay Next Track" : "Autoplay Next Video";
    items = [
      ...(mediaKind !== "image"
        ? ([
            {
              type: "item",
              id: "speed",
              label: "Playback Speed",
              submenu: SPEEDS.map((rate) => ({
                type: "item" as const,
                id: `speed-${rate}`,
                label: rate === 1 ? "Normal" : `${rate}×`,
                checked: Math.abs(settings.playback_speed - rate) < 0.001,
                onSelect: () => {
                  void invoke("set_playback_speed", { rate }).catch(report);
                },
              })),
            },
          ] as DropdownEntry[])
        : []),
      ...(mediaKind === "video"
        ? ([
            {
              type: "item",
              id: "subtitles",
              label: "Subtitles",
              checked: settings.subtitles_enabled,
              keepOpen: true,
              onSelect: () => {
                const enabled = !settings.subtitles_enabled;
                setSettings({ ...settings, subtitles_enabled: enabled });
                void invoke("set_subtitles_enabled", { enabled }).catch(report);
              },
            },
            {
              type: "item",
              id: "dynamic-fullscreen",
              label: "Dynamic Fullscreen",
              checked: settings.dynamic_fullscreen,
              keepOpen: true,
              onSelect: () => {
                const enabled = !settings.dynamic_fullscreen;
                setSettings({ ...settings, dynamic_fullscreen: enabled });
                void invoke("set_dynamic_fullscreen", { enabled }).catch(report);
              },
            },
          ] as DropdownEntry[])
        : []),
      { type: "separator" },
      ...(mediaKind !== "image"
        ? ([
            {
              type: "item",
              id: "autoplay",
              label: autoplayLabel,
              checked: settings.autoplay,
              keepOpen: true,
              onSelect: () => {
                const enabled = !settings.autoplay;
                setSettings({ ...settings, autoplay: enabled });
                void invoke("set_autoplay", { enabled }).catch(report);
              },
            },
          ] as DropdownEntry[])
        : []),
      ...(playlist.items.length > 1
        ? ([
            {
              type: "item",
              id: "playlist",
              label: `Playlist (${playlist.index + 1}/${playlist.items.length})`,
              submenu: playlistEntries(playlist),
            },
            {
              type: "item",
              id: "next-video",
              label: "Next",
              disabled: playlist.index >= playlist.items.length - 1,
              onSelect: () => {
                void invoke("playlist_step", { delta: 1 }).catch(report);
              },
            },
            {
              type: "item",
              id: "previous-video",
              label: "Previous",
              disabled: playlist.index <= 0,
              onSelect: () => {
                void invoke("playlist_step", { delta: -1 }).catch(report);
              },
            },
          ] as DropdownEntry[])
        : []),
      { type: "separator" },
      {
        type: "item",
        id: "all-settings",
        label: "All Settings…",
        onSelect: () => {
          void invoke("open_settings_window", { pane: "playback" }).catch(report);
        },
      },
    ];
  } else if (kind === "language" && tracks) {
    const audio: DropdownEntry[] = tracks.audio.length
      ? tracks.audio.map((track) => ({
          type: "item" as const,
          id: `audio-${track.index}`,
          label: trackLabel(track),
          checked: track.selected,
          onSelect: () => {
            void invoke("select_audio_track", { index: track.index }).catch(report);
          },
        }))
      : [{ type: "item", id: "no-audio", label: "No audio tracks", disabled: true }];
    const subtitles: DropdownEntry[] = [
      {
        type: "item",
        id: "subtitles-off",
        label: "Off",
        checked: !tracks.subtitles_enabled,
        onSelect: () => {
          void invoke("set_subtitles_enabled", { enabled: false }).catch(report);
        },
      },
      ...tracks.subtitles.map((track) => ({
        type: "item" as const,
        id: `subtitle-${track.index}`,
        label: trackLabel(track),
        checked: track.selected,
        onSelect: () => {
          void invoke("select_subtitle_track", { index: track.index }).catch(report);
        },
      })),
    ];
    items = [
      { type: "label", label: "Audio" },
      ...audio,
      ...(mediaKind === "video"
        ? ([
            { type: "separator" },
            { type: "label", label: "Subtitles" },
            ...subtitles,
          ] as DropdownEntry[])
        : []),
    ];
  }

  if (!kind) {
    return null;
  }
  return (
    <div style={{ padding: PAD, width: "fit-content" }}>
      <div ref={panelRef} style={{ width: PANEL_WIDTH }}>
        <Dropdown key={kind} items={items} width={PANEL_WIDTH} onClose={close} />
      </div>
    </div>
  );
}
