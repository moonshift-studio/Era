import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  ChevronLeft,
  ChevronRight,
  FastForward,
  Languages,
  Maximize,
  Pause,
  Play,
  Rewind,
  Settings,
  Volume1,
  Volume2,
  VolumeX,
} from "lucide-react";
import { GlassButton, GlassSlider, LiquidGlassSurface } from "glass-ui";
import { AudioVisualizer } from "./AudioVisualizer";
import TitleBar from "./TitleBar";
import { SettingsWindow } from "./settings/SettingsWindow";
import { SubtitleOverlay } from "./SubtitleOverlay";
import { QuickMenu } from "./QuickMenu";
import { Notifications } from "./Notifications";
import { SeekPreview } from "./SeekPreview";

const playerEvents = {
  error: "player:error",
  open: "player:open",
  source: "player:source",
  state: "player:state",
  time: "player:time",
  kind: "player:kind",
} as const;

type PlayerTime = {
  position: number;
  duration: number;
};

type MediaKind = "video" | "audio" | "image";

interface PlaylistView {
  items: Array<{ path: string; name: string }>;
  index: number;
}

function errorMessage(reason: unknown): string {
  return reason instanceof Error ? reason.message : String(reason);
}

function publish<T>(event: string, payload: T): void {
  void emit(event, payload).catch((reason: unknown) => {
    console.error(`Could not publish ${event}:`, reason);
  });
}

function formatTime(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds < 0) {
    return "00:00";
  }
  const total = Math.floor(seconds);
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const remainder = total % 60;
  return hours > 0
    ? `${hours}:${String(minutes).padStart(2, "0")}:${String(remainder).padStart(2, "0")}`
    : `${String(minutes).padStart(2, "0")}:${String(remainder).padStart(2, "0")}`;
}

function VideoPlayer() {
  const openingRef = useRef(false);
  const [videoTitle, setVideoTitle] = useState("");
  const [hasVideo, setHasVideo] = useState(false);
  const [kind, setKind] = useState<MediaKind>("video");
  const [error, setError] = useState<string | null>(null);
  const [controlsVisible, setControlsVisible] = useState(true);

  useEffect(() => {
    void invoke<MediaKind>("get_media_kind")
      .then(setKind)
      .catch(() => undefined);
  }, []);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<boolean>("controls:visible", (event) => setControlsVisible(event.payload)).then(
      (dispose) => (disposed ? dispose() : (unlisten = dispose)),
    );

    function handleKey(event: KeyboardEvent) {
      const target = event.target as HTMLElement | null;
      if (target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA")) {
        return;
      }
      switch (event.key) {
        case "Escape":
          void invoke("exit_fullscreen").catch(() => undefined);
          break;
        case " ":
        case "ArrowLeft":
        case "ArrowRight":
          // Playback keys are handled natively; only stop buttons reacting to them.
          event.preventDefault();
          break;
      }
    }
    window.addEventListener("keydown", handleKey);
    return () => {
      disposed = true;
      unlisten?.();
      window.removeEventListener("keydown", handleKey);
    };
  }, []);

  async function openVideo() {
    if (openingRef.current) {
      return;
    }
    openingRef.current = true;
    try {
      const selected = await invoke<string | null>("pick_video");
      if (typeof selected !== "string") {
        return;
      }

      await invoke("open_media", { source: selected });
      setError(null);
    } catch (reason) {
      const message = errorMessage(reason);
      setError(message);
      publish(playerEvents.error, message);
    } finally {
      openingRef.current = false;
    }
  }

  useEffect(() => {
    let disposed = false;
    let unlisten: Array<() => void> = [];

    void Promise.all([
      listen<string>(playerEvents.error, (event) => setError(event.payload)),
      listen<string>("media-error", (event) => setError(event.payload)),
      listen<string>("player:opened", (event) => {
        setVideoTitle(event.payload.split(/[\\/]/).pop() || event.payload);
        setHasVideo(true);
        setError(null);
      }),
      listen<MediaKind>(playerEvents.kind, (event) => setKind(event.payload)),
      listen(playerEvents.open, () => {
        void openVideo();
      }),
    ])
      .then((listeners) => {
        if (disposed) {
          listeners.forEach((dispose) => dispose());
        } else {
          unlisten = listeners;
        }
      })
      .catch((reason: unknown) => {
        setError(errorMessage(reason));
      });

    return () => {
      disposed = true;
      unlisten.forEach((dispose) => dispose());
    };
  }, []);

  return (
    <main className="player-shell">
      <TitleBar videoTitle={videoTitle} onOpen={() => void openVideo()} onError={setError} />
      <section className="video-player">
        {!hasVideo && <div className="video-empty">Open a video, song, or image to begin</div>}
        {kind === "audio" && <AudioVisualizer />}
      </section>
      {controlsVisible && (
        <div className="control-glass-anchor" aria-hidden="true">
          <LiquidGlassSurface
            className="glass-anchor-surface"
            radiusPx={999}
            shape="pill"
            transition="instant"
            backdrop="local"
          />
        </div>
      )}
      {error && (
        <div className="player-error" role="alert">
          {error}
          <button onClick={() => setError(null)} aria-label="Dismiss error">×</button>
        </div>
      )}
    </main>
  );
}
function ControlContainer() {
  const [playing, setPlaying] = useState(false);
  const [position, setPosition] = useState(0);
  const [duration, setDuration] = useState(0);
  const [hasSource, setHasSource] = useState(false);
  const [scrubPosition, setScrubPosition] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const scrubbingRef = useRef(false);
  const [volume, setVolume] = useState(0.8);
  const [muted, setMuted] = useState(false);
  const [visible, setVisible] = useState(true);
  const [kind, setKind] = useState<MediaKind>("video");
  const [title, setTitle] = useState("");
  const [playlist, setPlaylist] = useState<PlaylistView>({ items: [], index: 0 });
  const volumeRef = useRef(0.8);
  const mutedRef = useRef(false);
  const displayedPosition = scrubPosition ?? position;
  const sourceRef = useRef<string | null>(null);
  const hoverRef = useRef(false);
  const previewBusy = useRef(false);
  const previewPending = useRef<{ seconds: number; clientX: number } | null>(null);

  function pumpPreview() {
    const next = previewPending.current;
    const source = sourceRef.current;
    if (previewBusy.current || !next || !source) {
      return;
    }
    previewPending.current = null;
    previewBusy.current = true;
    const rect = document.querySelector(".time-scrubber")?.getBoundingClientRect();
    invoke("preview_at", {
      source,
      seconds: next.seconds,
      clientX: next.clientX,
      sliderTop: rect?.top ?? 0,
      sliderLeft: rect?.left ?? 0,
      sliderRight: rect?.right ?? 0,
      sliderBottom: rect?.bottom ?? 0,
    })
      .catch(() => undefined)
      .finally(() => {
        previewBusy.current = false;
        if (hoverRef.current) {
          pumpPreview();
        } else {
          void invoke("hide_preview").catch(() => undefined);
        }
      });
  }

  function hoverScrubber(hover: { value: number; clientX: number } | null) {
    hoverRef.current = hover !== null;
    if (!hover) {
      previewPending.current = null;
      void invoke("hide_preview").catch(() => undefined);
      return;
    }
    previewPending.current = { seconds: hover.value, clientX: hover.clientX };
    pumpPreview();
  }

  useEffect(() => {
    if (!visible) {
      hoverScrubber(null);
    }
  }, [visible]);

  useEffect(() => {
    invoke<{ volume: number }>("get_settings")
      .then((settings) => {
        setVolume(settings.volume);
        volumeRef.current = settings.volume;
      })
      .catch(() => undefined);
  }, []);
  useEffect(() => {
    void invoke<MediaKind>("get_media_kind")
      .then((value) => setKind(value))
      .catch(() => undefined);
    void invoke<PlaylistView>("get_playlist")
      .then(setPlaylist)
      .catch(() => undefined);
  }, []);
  useEffect(() => {
    let disposed = false;
    let unlisten: Array<() => void> = [];

    void Promise.all([
      listen<boolean>("controls:visible", (event) => setVisible(event.payload)),
      listen<boolean>(playerEvents.state, (event) => setPlaying(event.payload)),
      listen<MediaKind>(playerEvents.kind, (event) => setKind(event.payload)),
      listen<string>(playerEvents.source, (event) => {
        sourceRef.current = event.payload;
        setTitle(event.payload.split(/[\\/]/).pop() || event.payload);
        // A load resets the engine's audio; re-apply the user's choice.
        void invoke("set_volume", { volume: volumeRef.current }).catch(() => undefined);
        void invoke("set_muted", { muted: mutedRef.current }).catch(() => undefined);
        void invoke<PlaylistView>("get_playlist")
          .then(setPlaylist)
          .catch(() => undefined);
        setHasSource(true);
        setPlaying(false);
        setPosition(0);
        setDuration(0);
        setError(null);
      }),
      listen<PlayerTime>(playerEvents.time, (event) => {
        setPosition(event.payload.position);
        setDuration(event.payload.duration);
        if (!scrubbingRef.current) {
          setScrubPosition(null);
        }
      }),
      listen<string>(playerEvents.error, (event) => setError(event.payload)),
      listen<string>("media-error", (event) => setError(event.payload)),
    ])
      .then((listeners) => {
        if (disposed) {
          listeners.forEach((dispose) => dispose());
        } else {
          unlisten = listeners;
        }
      })
      .catch((reason: unknown) => {
        setError(errorMessage(reason));
      });

    return () => {
      disposed = true;
      unlisten.forEach((dispose) => dispose());
    };
  }, []);

  async function togglePlayback() {
    const nextPlaying = !playing;
    setError(null);
    try {
      await invoke(nextPlaying ? "play_media" : "pause_media");
    } catch (reason) {
      setError(errorMessage(reason));
    }
  }

  async function seekTo(value: number) {
    const nextPosition = Math.max(0, Math.min(duration, value));
    if (!Number.isFinite(nextPosition)) {
      return;
    }

    setError(null);
    scrubbingRef.current = false;
    setScrubPosition(null);
    setPosition(nextPosition);
    try {
      await invoke("seek_media", { positionMicros: Math.round(nextPosition * 1_000_000) });
    } catch (reason) {
      setError(errorMessage(reason));
    }
  }

  function skipBy(seconds: number) {
    void seekTo(displayedPosition + seconds);
  }

  function stepPlaylist(delta: number) {
    void invoke("playlist_step", { delta }).catch((reason: unknown) =>
      setError(errorMessage(reason)),
    );
  }

  function reportError(reason: unknown) {
    setError(errorMessage(reason));
  }

  function openQuickMenu(kind: "settings" | "language", button: HTMLElement) {
    const rect = button.getBoundingClientRect();
    void invoke("open_quick_menu", {
      kind,
      anchorX: rect.left + rect.width / 2,
      anchorTop: rect.top,
    }).catch(reportError);
  }

  function changeVolume(value: number) {
    setVolume(value);
    volumeRef.current = value;
    const nextMuted = value <= 0;
    setMuted(nextMuted);
    mutedRef.current = nextMuted;
    void invoke("set_volume", { volume: value }).catch(reportError);
    void invoke("set_muted", { muted: nextMuted }).catch(reportError);
  }

  function changeMuted(next: boolean) {
    if (!next && volume <= 0) {
      changeVolume(0.5);
      return;
    }
    setMuted(next);
    mutedRef.current = next;
    void invoke("set_muted", { muted: next }).catch(reportError);
  }

  const VolumeIcon = muted || volume <= 0 ? VolumeX : volume < 0.5 ? Volume1 : Volume2;

  const transport = (
    <>
      <GlassButton onClick={() => skipBy(-10)} disabled={!hasSource} aria-label="Back 10 seconds">
        <Rewind size={18} fill="currentColor" />
      </GlassButton>
      <GlassButton
        variant="primary"
        onClick={() => void togglePlayback()}
        disabled={!hasSource}
        aria-label={playing ? "Pause" : "Play"}
      >
        {playing ? <Pause size={18} fill="currentColor" /> : <Play size={18} fill="currentColor" />}
      </GlassButton>
      <GlassButton onClick={() => skipBy(10)} disabled={!hasSource} aria-label="Forward 10 seconds">
        <FastForward size={18} fill="currentColor" />
      </GlassButton>
    </>
  );

  const timeline = (
    <>
      <span className="timestamp">{formatTime(displayedPosition)}</span>
      <GlassSlider
        className="time-scrubber"
        min={0}
        max={duration || 1}
        step={0.1}
        value={Math.min(displayedPosition, duration || displayedPosition)}
        disabled={!hasSource || duration <= 0}
        label="Playback position"
        onChange={(value) => {
          scrubbingRef.current = true;
          setScrubPosition(value);
        }}
        onCommit={(value) => void seekTo(value)}
        onHover={hoverScrubber}
      />
      <span className="timestamp">{formatTime(duration)}</span>
    </>
  );

  const volumeControls = (
    <div className="volume-group">
      <GlassButton onClick={() => changeMuted(!muted)} aria-label={muted ? "Unmute" : "Mute"}>
        <VolumeIcon size={18} fill="currentColor" />
      </GlassButton>
      <div className="volume-slider">
        <GlassSlider
          min={0}
          max={1}
          step={0.01}
          value={muted ? 0 : volume}
          label="Volume"
          onChange={changeVolume}
          onCommit={changeVolume}
        />
      </div>
    </div>
  );

  const settingsButton = (
    <GlassButton
      aria-label="Settings"
      onClick={(event) => openQuickMenu("settings", event.currentTarget)}
    >
      <Settings size={18} />
    </GlassButton>
  );

  const languageButton = (
    <GlassButton
      aria-label={kind === "video" ? "Audio and subtitle tracks" : "Audio tracks"}
      onClick={(event) => openQuickMenu("language", event.currentTarget)}
    >
      <Languages size={18} />
    </GlassButton>
  );

  const fullscreenButton = (
    <GlassButton
      onClick={() => void invoke("toggle_fullscreen").catch((reason: unknown) => setError(errorMessage(reason)))}
      aria-label="Toggle fullscreen"
    >
      <Maximize size={18} />
    </GlassButton>
  );

  return (
    <div className={`control-container${visible ? "" : " control-hidden"}`}>
      <div className={`controls controls-${kind}`}>
        {error ? (
          <span className="control-error" role="alert" title={error}>
            {error}
          </span>
        ) : kind === "image" ? (
          <>
            <GlassButton
              onClick={() => stepPlaylist(-1)}
              disabled={!hasSource || playlist.index <= 0}
              aria-label="Previous image"
            >
              <ChevronLeft size={18} />
            </GlassButton>
            <span className="control-title" title={title}>
              {title || "Image"}
            </span>
            <GlassButton
              onClick={() => stepPlaylist(1)}
              disabled={!hasSource || playlist.index >= playlist.items.length - 1}
              aria-label="Next image"
            >
              <ChevronRight size={18} />
            </GlassButton>
            {settingsButton}
            {fullscreenButton}
          </>
        ) : (
          <>
            {transport}
            {timeline}
            {volumeControls}
            {languageButton}
            {settingsButton}
            {kind === "video" && fullscreenButton}
          </>
        )}
      </div>
    </div>
  );
}

function PlayerApp() {
  const isControlsWindow = getCurrentWindow().label === "controls";
  const initializationStarted = useRef(false);

  useEffect(() => {
    document.documentElement.classList.toggle("controls-window", isControlsWindow);
    if (!isControlsWindow && !initializationStarted.current) {
      initializationStarted.current = true;
      void invoke("initialize_controls_window").catch((reason: unknown) => {
        const message = errorMessage(reason);
        console.error("Could not initialize the controls window:", message);
        publish(playerEvents.error, message);
      });
    }
    return () => document.documentElement.classList.remove("controls-window");
  }, [isControlsWindow]);

  return isControlsWindow ? <ControlContainer /> : <VideoPlayer />;
}

export default function App() {
  const label = getCurrentWindow().label;
  if (label === "settings") {
    return <SettingsWindow />;
  }
  if (label === "quickmenu") {
    return <QuickMenu />;
  }
  if (label === "notifications") {
    return <Notifications />;
  }
  if (label === "preview") {
    return <SeekPreview />;
  }
  return label === "subtitles" ? <SubtitleOverlay /> : <PlayerApp />;
}
