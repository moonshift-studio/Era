import { useCallback, useEffect, useState } from "react";
import { ToggleSwitch } from "./ToggleSwitch";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ChevronRight, Droplets, Gauge, Languages, RefreshCw, RotateCcw, Type } from "lucide-react";
import { GlassSidebar, type GlassSidebarItem } from "glass-ui";
import { SettingsGroup, OptionRow } from "./OptionRow";
import { SliderRow } from "./SliderRow";
import { RadioGroup, RadioOption } from "./RadioOption";
import { UpdatesPane } from "./UpdatesPane";
import "./settings.css";

interface Material {
  quality: string;
  refractionStrength: number;
  edgeBand: number;
  blurRadius: number;
  blurSamples: number;
  tintStrength: number;
  tintColor: [number, number, number];
  vibrancy: number;
  vibrancySaturation: number;
  chromaticOffset: number;
  chromaticBlend: number;
  outlineStrength: number;
  outlineThickness: number;
  outlineAngle: number;
  outlineMirror: number;
  outlineFade: number;
  borderThickness: number;
  borderOpacity: number;
  turbulenceStrength: number;
  turbulenceScale: number;
  wobble: number;
}

interface TrackEntry {
  index: number;
  codec: string | null;
  language: string | null;
  title: string | null;
  selected: boolean;
}

interface TrackList {
  audio: TrackEntry[];
  subtitles: TrackEntry[];
  subtitles_enabled: boolean;
}

interface SubtitleStyle {
  font_family: string;
  size_scale: number;
  bold: boolean;
  text_color: string;
  background_color: string;
  background_opacity: number;
  outline: boolean;
  bottom_offset: number;
}

interface AppSettings {
  playback_speed: number;
  volume: number;
  dynamic_fullscreen: boolean;
  autoplay: boolean;
  subtitles_enabled: boolean;
  subtitle_style: SubtitleStyle;
}

const DEFAULT_SUBTITLE_STYLE: SubtitleStyle = {
  font_family: "sans",
  size_scale: 1,
  bold: true,
  text_color: "#ffffff",
  background_color: "#000000",
  background_opacity: 0.55,
  outline: true,
  bottom_offset: 110,
};

const SUBTITLE_FONTS = [
  { value: "sans", label: "Sans" },
  { value: "serif", label: "Serif" },
  { value: "mono", label: "Mono" },
];

const PANES: GlassSidebarItem[] = [
  { id: "playback", label: "Playback", icon: <Gauge size={15} strokeWidth={2} /> },
  { id: "tracks", label: "Audio & Subtitles", icon: <Languages size={15} strokeWidth={2} /> },
  { id: "subtitle-style", label: "Subtitle Style", icon: <Type size={15} strokeWidth={2} /> },
  { id: "liquid-glass", label: "Liquid Glass", icon: <Droplets size={15} strokeWidth={2} /> },
  { id: "updates", label: "Updates", icon: <RefreshCw size={15} strokeWidth={2} /> },
];

/** Every searchable entry; the sidebar search drives a results page from it. */
const SEARCH_INDEX: Array<{ pane: string; group: string; label: string; keywords?: string[] }> = [
  { pane: "playback", group: "Speed", label: "Playback speed", keywords: ["rate", "faster", "slower"] },
  { pane: "playback", group: "Playlist", label: "Autoplay next video", keywords: ["playlist", "continue", "queue"] },
  { pane: "playback", group: "Fullscreen", label: "Dynamic fullscreen", keywords: ["frame", "title bar"] },
  { pane: "tracks", group: "Audio", label: "Audio track", keywords: ["language", "dub"] },
  { pane: "tracks", group: "Subtitles", label: "Subtitle track", keywords: ["captions", "cc", "off"] },
  { pane: "subtitle-style", group: "Text", label: "Font", keywords: ["family", "typeface"] },
  { pane: "subtitle-style", group: "Text", label: "Size" },
  { pane: "subtitle-style", group: "Text", label: "Bold" },
  { pane: "subtitle-style", group: "Text", label: "Text color" },
  { pane: "subtitle-style", group: "Background", label: "Background color" },
  { pane: "subtitle-style", group: "Background", label: "Background opacity" },
  { pane: "subtitle-style", group: "Position", label: "Distance from bottom" },
  { pane: "subtitle-style", group: "Text", label: "Outline shadow" },
  { pane: "liquid-glass", group: "Performance", label: "Quality", keywords: ["gpu", "tier", "efficiency"] },
  { pane: "liquid-glass", group: "Liquid Glass", label: "Refraction strength" },
  { pane: "liquid-glass", group: "Liquid Glass", label: "Edge band" },
  { pane: "liquid-glass", group: "Liquid Glass", label: "Blur radius" },
  { pane: "liquid-glass", group: "Liquid Glass", label: "Blur samples" },
  { pane: "liquid-glass", group: "Liquid Glass", label: "Tint strength", keywords: ["color", "hue"] },
  { pane: "liquid-glass", group: "Liquid Glass", label: "Tint color" },
  { pane: "liquid-glass", group: "Liquid Glass", label: "Vibrancy" },
  { pane: "liquid-glass", group: "Liquid Glass", label: "Vibrancy saturation" },
  { pane: "liquid-glass", group: "Liquid Glass", label: "Chromatic offset", keywords: ["aberration"] },
  { pane: "liquid-glass", group: "Liquid Glass", label: "Chromatic blend", keywords: ["aberration"] },
  { pane: "liquid-glass", group: "Outline", label: "Strength" },
  { pane: "liquid-glass", group: "Outline", label: "Thickness" },
  { pane: "liquid-glass", group: "Outline", label: "Light angle" },
  { pane: "liquid-glass", group: "Outline", label: "Mirror" },
  { pane: "liquid-glass", group: "Outline", label: "Fade distance" },
  { pane: "liquid-glass", group: "Black border", label: "Thickness" },
  { pane: "liquid-glass", group: "Black border", label: "Opacity" },
  { pane: "liquid-glass", group: "Reveal animation", label: "Turbulence strength" },
  { pane: "liquid-glass", group: "Reveal animation", label: "Turbulence scale" },
  { pane: "liquid-glass", group: "Reveal animation", label: "Wobble" },
  { pane: "updates", group: "Version", label: "Current version" },
  { pane: "updates", group: "Version", label: "Check GitHub releases for a new version", keywords: ["upgrade", "release", "new version"] },
  { pane: "updates", group: "Update", label: "Update and restart", keywords: ["install"] },
];

const SPEEDS = [0.5, 0.75, 1, 1.25, 1.5, 2];

const TINT_PRESETS: Array<{ name: string; color: [number, number, number] }> = [
  { name: "Black", color: [0.0, 0.0, 0.0] },
  { name: "Blue", color: [0.15, 0.5, 1.0] },
  { name: "Purple", color: [0.65, 0.35, 0.95] },
  { name: "Pink", color: [1.0, 0.4, 0.7] },
  { name: "Red", color: [1.0, 0.25, 0.25] },
  { name: "Green", color: [0.3, 0.85, 0.4] },
  { name: "Graphite", color: [0.65, 0.65, 0.7] },
];

const clamp01 = (channel: number) => Math.min(Math.max(channel, 0), 1);

function tintToHex(tint: [number, number, number]): string {
  return `#${tint
    .map((channel) => Math.round(clamp01(channel) * 255).toString(16).padStart(2, "0"))
    .join("")}`;
}

function hexToTint(hex: string): [number, number, number] {
  return [0, 2, 4].map(
    (offset) => Number.parseInt(hex.slice(1 + offset, 3 + offset), 16) / 255,
  ) as [number, number, number];
}

const sameTint = (a: [number, number, number], b: [number, number, number]) =>
  a.every((channel, index) => Math.abs(channel - b[index]) < 0.01);

function trackLabel(track: TrackEntry, position: number): string {
  const parts = [track.title, track.language?.toUpperCase(), track.codec?.toUpperCase()].filter(
    (part): part is string => Boolean(part),
  );
  return parts.length > 0 ? parts.join(" · ") : `Track ${position + 1}`;
}

export function SettingsWindow() {
  const [pane, setPane] = useState(() => {
    const requested = window.location.hash.slice(1);
    return PANES.some((candidate) => candidate.id === requested) ? requested : "playback";
  });
  const [query, setQuery] = useState("");
  const [material, setMaterial] = useState<Material | null>(null);
  const [speed, setSpeed] = useState(1);
  const [dynamicFullscreen, setDynamicFullscreen] = useState(false);
  const [autoplay, setAutoplay] = useState(true);
  const [subtitleStyle, setSubtitleStyle] = useState<SubtitleStyle>(DEFAULT_SUBTITLE_STYLE);
  const [tracks, setTracks] = useState<TrackList>({
    audio: [],
    subtitles: [],
    subtitles_enabled: false,
  });
  const [error, setError] = useState<string | null>(null);

  const refreshTracks = useCallback(() => {
    invoke<TrackList>("get_tracks")
      .then(setTracks)
      .catch((reason: unknown) => setError(String(reason)));
  }, []);

  useEffect(() => {
    invoke<Material>("get_material").then(setMaterial).catch((reason) => setError(String(reason)));
    invoke<AppSettings>("get_settings")
      .then((settings) => {
        setSpeed(settings.playback_speed);
        setDynamicFullscreen(settings.dynamic_fullscreen);
        setAutoplay(settings.autoplay);(settings.subtitle_style);
      })
      .catch((reason) => setError(String(reason)));
    refreshTracks();
  }, [refreshTracks]);

  // The window is framed but its content is borderless-styled: Escape closes it.
  useEffect(() => {
    const unlisten = listen<string>("settings:pane", (event) => {
      if (PANES.some((candidate) => candidate.id === event.payload)) {
        setPane(event.payload);
        setQuery("");
        refreshTracks();
      }
    });
    return () => {
      void unlisten.then((dispose) => dispose());
    };
  }, [refreshTracks]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") {
        return;
      }
      const target = event.target as HTMLElement | null;
      if (target?.closest("input, textarea")) {
        return;
      }
      void getCurrentWindow().close();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  const updateMaterial = (patch: Partial<Material>) => {
    setMaterial((current) => (current ? { ...current, ...patch } : current));
    invoke<Material>("set_material", { patch }).catch((reason) => setError(String(reason)));
  };

  const changeSpeed = (rate: number) => {
    setSpeed(rate);
    invoke("set_playback_speed", { rate }).catch((reason) => setError(String(reason)));
  };

  const updateSubtitleStyle = (patch: Partial<SubtitleStyle>) => {
    const next = { ...subtitleStyle, ...patch };
    setSubtitleStyle(next);
    invoke("set_subtitle_style", { style: next }).catch((reason) => setError(String(reason)));
  };

  const selectTrack = (command: "select_audio_track" | "select_subtitle_track", index: number) => {
    invoke(command, { index })
      .then(() => window.setTimeout(refreshTracks, 400))
      .catch((reason) => setError(String(reason)));
  };

  const reset = async () => {
    try {
      setMaterial(await invoke<Material>("reset_material"));
      changeSpeed(1);
      updateSubtitleStyle(DEFAULT_SUBTITLE_STYLE);
      setDynamicFullscreen(false);
      await invoke("set_dynamic_fullscreen", { enabled: false });
    } catch (reason) {
      setError(String(reason));
    }
  };

  if (!material) {
    return <div className="settings-window">{error ?? "Loading…"}</div>;
  }

  const activePane = PANES.find((candidate) => candidate.id === pane) ?? PANES[0];
  const terms = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const searching = terms.length > 0;
  const searchResults = SEARCH_INDEX.filter((entry) => {
    const haystack = [
      entry.label,
      entry.group,
      PANES.find((candidate) => candidate.id === entry.pane)?.label ?? "",
      ...(entry.keywords ?? []),
    ]
      .join(" ")
      .toLowerCase();
    return terms.every((term) => haystack.includes(term));
  });

  return (
    <div className="settings-window">
      <GlassSidebar
        items={PANES}
        activeId={activePane.id}
        onSelect={(id) => {
          setPane(id);
          setQuery("");
          if (id === "tracks") {
            refreshTracks();
          }
        }}
        search={query}
        onSearchChange={setQuery}
        placeholder="Search"
      />
      <main className="settings-content">
        <h1 className="settings-content-title">
          {searching ? `Results for “${query.trim()}”` : activePane.label}
        </h1>
        {error && <p className="settings-pane-note error">{error}</p>}

        {searching && (
          <>
            {searchResults.length === 0 && <p className="settings-pane-note">No matching settings.</p>}
            {PANES.map(({ id, label }) => {
              const matches = searchResults.filter((entry) => entry.pane === id);
              if (matches.length === 0) {
                return null;
              }
              return (
                <SettingsGroup key={id} title={label}>
                  {matches.map((entry) => (
                    <button
                      key={`${entry.group}-${entry.label}`}
                      type="button"
                      className="settings-search-result"
                      onClick={() => {
                        setPane(id);
                        setQuery("");
                      }}
                    >
                      <span className="settings-search-result-text">
                        <span className="settings-search-result-label">{entry.label}</span>
                        <span className="settings-search-result-path">
                          {label} → {entry.group}
                        </span>
                      </span>
                      <ChevronRight size={14} strokeWidth={2} aria-hidden />
                    </button>
                  ))}
                </SettingsGroup>
              );
            })}
          </>
        )}

        {!searching && activePane.id === "playback" && (
          <SettingsGroup title="Speed">
            <OptionRow label="Playback speed">
              <RadioGroup>
                {SPEEDS.map((value) => (
                  <RadioOption
                    key={value}
                    label={`${value}×`}
                    checked={Math.abs(speed - value) < 0.001}
                    onSelect={() => changeSpeed(value)}
                  />
                ))}
              </RadioGroup>
            </OptionRow>
            <SliderRow
              label="Custom speed"
              value={speed}
              min={0.25}
              max={4}
              step={0.05}
              format={(value) => `${value.toFixed(2)}×`}
              onChange={changeSpeed}
            />
          </SettingsGroup>
        )}

        {!searching && activePane.id === "playback" && (
          <SettingsGroup title="Playlist">
            <OptionRow label="Autoplay next video">
              <ToggleSwitch
                label="Autoplay next video"
                checked={autoplay}
                onChange={(enabled) => {
                  setAutoplay(enabled);
                  invoke("set_autoplay", { enabled }).catch((reason) => setError(String(reason)));
                }}
              />
            </OptionRow>
            <p className="settings-pane-note">
              Opening a video builds a playlist from its folder. With autoplay on, the next video
              starts when one ends. Press N or P to skip to the next or previous video.
            </p>
          </SettingsGroup>
        )}

        {!searching && activePane.id === "playback" && (
          <SettingsGroup title="Fullscreen">
            <OptionRow label="Dynamic fullscreen">
              <ToggleSwitch
                label="Dynamic fullscreen"
                checked={dynamicFullscreen}
                onChange={(enabled) => {
                  setDynamicFullscreen(enabled);
                  invoke("set_dynamic_fullscreen", { enabled }).catch((reason) =>
                    setError(String(reason)),
                  );
                }}
              />
            </OptionRow>
            <p className="settings-pane-note">
              The fullscreen button hides the title bar and keeps the window at its current size
              and position, so the video fills the space the frame used.
            </p>
          </SettingsGroup>
        )}

        {!searching && activePane.id === "tracks" && (
          <>
            <SettingsGroup title="Audio">
              {tracks.audio.length === 0 && (
                <p className="settings-pane-note">No audio tracks. Open a video first.</p>
              )}
              {tracks.audio.map((track, position) => (
                <OptionRow key={track.index} label={trackLabel(track, position)}>
                  <RadioOption
                    title={trackLabel(track, position)}
                    checked={track.selected}
                    onSelect={() => selectTrack("select_audio_track", track.index)}
                  />
                </OptionRow>
              ))}
            </SettingsGroup>
            <SettingsGroup title="Subtitles">
              {tracks.subtitles.length === 0 && (
                <p className="settings-pane-note">This video has no subtitle tracks.</p>
              )}
              {tracks.subtitles.length > 0 && (
                <OptionRow label="Off">
                  <RadioOption
                    title="Off"
                    checked={!tracks.subtitles_enabled}
                    onSelect={() => {
                      setTracks((current) => ({ ...current, subtitles_enabled: false }));
                      invoke("set_subtitles_enabled", { enabled: false }).catch((reason) =>
                        setError(String(reason)),
                      );
                    }}
                  />
                </OptionRow>
              )}
              {tracks.subtitles.map((track, position) => (
                <OptionRow key={track.index} label={trackLabel(track, position)}>
                  <RadioOption
                    title={trackLabel(track, position)}
                    checked={track.selected}
                    onSelect={() => selectTrack("select_subtitle_track", track.index)}
                  />
                </OptionRow>
              ))}
            </SettingsGroup>
            <p className="settings-pane-note">
              Switching tracks briefly reloads the stream at the current position. Your choice is
              remembered and applied to similar videos (same series, folder or track layout).
            </p>
            <div className="settings-footer">
              <button
                type="button"
                className="settings-reset-button"
                onClick={() => {
                  invoke("forget_track_memory").catch((reason) => setError(String(reason)));
                }}
              >
                Forget remembered tracks
              </button>
            </div>
          </>
        )}

        {!searching && activePane.id === "subtitle-style" && (
          <>
            <SettingsGroup title="Text">
              <OptionRow label="Font">
                <RadioGroup>
                  {SUBTITLE_FONTS.map((font) => (
                    <RadioOption
                      key={font.value}
                      label={font.label}
                      checked={subtitleStyle.font_family === font.value}
                      onSelect={() => updateSubtitleStyle({ font_family: font.value })}
                    />
                  ))}
                </RadioGroup>
              </OptionRow>
              <SliderRow
                label="Size"
                value={subtitleStyle.size_scale}
                min={0.5}
                max={2.5}
                step={0.05}
                format={(value) => `${Math.round(value * 100)}%`}
                onChange={(size_scale) => updateSubtitleStyle({ size_scale })}
              />
              <OptionRow label="Bold">
                <ToggleSwitch
                  label="Bold"
                  checked={subtitleStyle.bold}
                  onChange={(bold) => updateSubtitleStyle({ bold })}
                />
              </OptionRow>
              <OptionRow label="Outline shadow">
                <ToggleSwitch
                  label="Outline shadow"
                  checked={subtitleStyle.outline}
                  onChange={(outline) => updateSubtitleStyle({ outline })}
                />
              </OptionRow>
              <OptionRow label="Text color">
                <input
                  type="color"
                  className="settings-color-input"
                  aria-label="Subtitle text color"
                  value={subtitleStyle.text_color}
                  onChange={(event) => updateSubtitleStyle({ text_color: event.currentTarget.value })}
                />
              </OptionRow>
            </SettingsGroup>
            <SettingsGroup title="Background">
              <OptionRow label="Background color">
                <input
                  type="color"
                  className="settings-color-input"
                  aria-label="Subtitle background color"
                  value={subtitleStyle.background_color}
                  onChange={(event) =>
                    updateSubtitleStyle({ background_color: event.currentTarget.value })
                  }
                />
              </OptionRow>
              <SliderRow
                label="Background opacity"
                value={subtitleStyle.background_opacity}
                min={0}
                max={1}
                step={0.05}
                format={(value) => `${Math.round(value * 100)}%`}
                onChange={(background_opacity) => updateSubtitleStyle({ background_opacity })}
              />
            </SettingsGroup>
            <SettingsGroup title="Position">
              <SliderRow
                label="Distance from bottom"
                value={subtitleStyle.bottom_offset}
                min={0}
                max={400}
                step={5}
                format={(value) => `${Math.round(value)} px`}
                onChange={(bottom_offset) => updateSubtitleStyle({ bottom_offset })}
              />
            </SettingsGroup>
            <p className="settings-pane-note">
              Applies to text subtitles. Picture-based subtitles (PGS, DVD) keep their own look.
            </p>
          </>
        )}

        {!searching && activePane.id === "liquid-glass" && (
          <>
            <SettingsGroup title="Performance" className="settings-card-padded">
              <OptionRow className="settings-row-stacked" label="Quality">
                <RadioGroup className="settings-quality-group">
                  {[
                    { value: "auto", label: "Auto" },
                    { value: "high", label: "High" },
                    { value: "balanced", label: "Balanced" },
                    { value: "efficiency", label: "Efficiency" },
                  ].map((option) => (
                    <RadioOption
                      key={option.value}
                      title={option.label}
                      label={option.label}
                      checked={material.quality === option.value}
                      onSelect={() => updateMaterial({ quality: option.value })}
                    />
                  ))}
                </RadioGroup>
              </OptionRow>
              <p className="settings-pane-note">
                Auto matches the tier to your GPU and power state. Lower tiers cap the backdrop
                refresh rate, run the blur at a reduced internal resolution and use a lighter
                composite shader — near-identical visuals for far less GPU work.
              </p>
            </SettingsGroup>
            <SettingsGroup title="Liquid Glass">
              <SliderRow label="Refraction strength" value={material.refractionStrength} min={0} max={30} step={0.5} onChange={(refractionStrength) => updateMaterial({ refractionStrength })} />
              <SliderRow label="Edge band" value={material.edgeBand} min={0} max={0.6} step={0.01} onChange={(edgeBand) => updateMaterial({ edgeBand })} />
              <SliderRow label="Blur radius" value={material.blurRadius} min={0} max={60} step={0.5} onChange={(blurRadius) => updateMaterial({ blurRadius })} />
              <SliderRow label="Blur samples" value={material.blurSamples} min={1} max={4} step={1} format={(value) => `${Math.round(value)} levels`} onChange={(blurSamples) => updateMaterial({ blurSamples })} />
              <SliderRow label="Tint strength" value={material.tintStrength} min={0} max={1} step={0.01} onChange={(tintStrength) => updateMaterial({ tintStrength })} />
              <SliderRow label="Vibrancy" value={material.vibrancy} min={0} max={1} step={0.01} onChange={(vibrancy) => updateMaterial({ vibrancy })} />
              <SliderRow label="Vibrancy saturation" value={material.vibrancySaturation} min={0} max={1} step={0.01} onChange={(vibrancySaturation) => updateMaterial({ vibrancySaturation })} />
              <OptionRow label="Tint color">
                <RadioGroup>
                  {TINT_PRESETS.map((preset) => (
                    <RadioOption
                      key={preset.name}
                      title={preset.name}
                      color={tintToHex(preset.color)}
                      checked={sameTint(material.tintColor, preset.color)}
                      onSelect={() => updateMaterial({ tintColor: preset.color })}
                    />
                  ))}
                  <input
                    type="color"
                    className="settings-color-input"
                    aria-label="Custom tint color"
                    value={tintToHex(material.tintColor)}
                    onChange={(event) => updateMaterial({ tintColor: hexToTint(event.currentTarget.value) })}
                  />
                </RadioGroup>
              </OptionRow>
              <SliderRow label="Chromatic offset" value={material.chromaticOffset} min={0} max={4} step={0.05} onChange={(chromaticOffset) => updateMaterial({ chromaticOffset })} />
              <SliderRow label="Chromatic blend" value={material.chromaticBlend} min={0} max={3} step={0.05} onChange={(chromaticBlend) => updateMaterial({ chromaticBlend })} />
            </SettingsGroup>

            <SettingsGroup title="Outline">
              <SliderRow label="Strength" value={material.outlineStrength} min={0} max={4} step={0.05} onChange={(outlineStrength) => updateMaterial({ outlineStrength })} />
              <SliderRow label="Thickness" value={material.outlineThickness} min={0} max={8} step={0.5} format={(value) => `${value.toFixed(1)} px`} onChange={(outlineThickness) => updateMaterial({ outlineThickness })} />
              <SliderRow label="Light angle" value={material.outlineAngle} min={0} max={360} step={5} format={(value) => `${Math.round(value)}°`} onChange={(outlineAngle) => updateMaterial({ outlineAngle })} />
              <SliderRow label="Mirror" value={material.outlineMirror} min={0} max={1} step={0.05} onChange={(outlineMirror) => updateMaterial({ outlineMirror })} />
              <SliderRow label="Fade distance" value={material.outlineFade} min={0} max={600} step={10} format={(value) => (value < 1 ? "auto" : `${Math.round(value)} px`)} onChange={(outlineFade) => updateMaterial({ outlineFade })} />
            </SettingsGroup>

            <SettingsGroup title="Black border">
              <SliderRow label="Thickness" value={material.borderThickness} min={0} max={8} step={0.5} format={(value) => (value < 0.25 ? "off" : `${value.toFixed(1)} px`)} onChange={(borderThickness) => updateMaterial({ borderThickness })} />
              <SliderRow label="Opacity" value={material.borderOpacity} min={0} max={1} step={0.05} onChange={(borderOpacity) => updateMaterial({ borderOpacity })} />
            </SettingsGroup>

            <SettingsGroup title="Reveal animation">
              <SliderRow label="Turbulence strength" value={material.turbulenceStrength} min={0} max={24} step={0.5} onChange={(turbulenceStrength) => updateMaterial({ turbulenceStrength })} />
              <SliderRow label="Turbulence scale" value={material.turbulenceScale} min={0.5} max={10} step={0.1} onChange={(turbulenceScale) => updateMaterial({ turbulenceScale })} />
              <SliderRow label="Wobble" value={material.wobble} min={0} max={2} step={0.05} onChange={(wobble) => updateMaterial({ wobble })} />
            </SettingsGroup>
          </>
        )}

        {!searching && activePane.id === "updates" && <UpdatesPane />}

        <div className="settings-footer">
          <button type="button" className="settings-reset-button" onClick={() => void reset()}>
            <RotateCcw size={14} />
            Reset all settings
          </button>
        </div>
      </main>
    </div>
  );
}
