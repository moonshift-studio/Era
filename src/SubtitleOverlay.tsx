import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";

interface SubtitleBitmap {
  rgba_base64: string;
  width: number;
  height: number;
  x: number;
  y: number;
}

interface SubtitleCue {
  text: string;
  bitmap: SubtitleBitmap | null;
  video_width: number;
  video_height: number;
}

/** Draws a bitmap cue (PGS/DVB/DVD) into a canvas at its native size. */
function BitmapCue({ bitmap }: { bitmap: SubtitleBitmap }) {
  const canvas = useRef<HTMLCanvasElement>(null);

  useEffect(() => {
    const context = canvas.current?.getContext("2d");
    if (!context) {
      return;
    }
    const binary = atob(bitmap.rgba_base64);
    const pixels = new Uint8ClampedArray(binary.length);
    for (let index = 0; index < binary.length; index += 1) {
      pixels[index] = binary.charCodeAt(index);
    }
    context.putImageData(new ImageData(pixels, bitmap.width, bitmap.height), 0, 0);
  }, [bitmap]);

  return (
    <canvas
      ref={canvas}
      width={bitmap.width}
      height={bitmap.height}
      style={{ width: "100%", height: "100%" }}
    />
  );
}

const FONT_STACKS: Record<string, string> = {
  sans: "system-ui, 'Segoe UI', sans-serif",
  serif: "Georgia, 'Times New Roman', serif",
  mono: "Consolas, 'Courier New', monospace",
};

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

function hexWithOpacity(hex: string, opacity: number): string {
  const value = (offset: number) => Number.parseInt(hex.slice(1 + offset, 3 + offset), 16) || 0;
  return `rgba(${value(0)}, ${value(2)}, ${value(4)}, ${opacity})`;
}

/** Transparent click-through overlay above the native video surface. */
export function SubtitleOverlay() {
  const [cue, setCue] = useState<SubtitleCue | null>(null);
  const [style, setStyle] = useState<SubtitleStyle | null>(null);

  useEffect(() => {
    document.documentElement.classList.add("overlay-window");
    const unlisten = listen<SubtitleCue | null>("subtitle:cue", (event) => setCue(event.payload));
    const unlistenSettings = listen<{ subtitle_style: SubtitleStyle }>(
      "settings:changed",
      (event) => setStyle(event.payload.subtitle_style),
    );
    void invoke<{ subtitle_style: SubtitleStyle }>("get_settings")
      .then((settings) => setStyle(settings.subtitle_style))
      .catch(() => undefined);
    return () => {
      document.documentElement.classList.remove("overlay-window");
      void unlisten.then((dispose) => dispose());
      void unlistenSettings.then((dispose) => dispose());
    };
  }, []);

  if (!cue) {
    return null;
  }

  if (cue.bitmap && cue.video_width > 0 && cue.video_height > 0) {
    // The video is letterboxed inside the overlay, so place the bitmap in a box
    // that matches the fitted video rectangle.
    const { bitmap } = cue;
    return (
      <div className="subtitle-video-box" style={{ aspectRatio: `${cue.video_width} / ${cue.video_height}` }}>
        <div
          style={{
            position: "absolute",
            left: `${(bitmap.x / cue.video_width) * 100}%`,
            top: `${(bitmap.y / cue.video_height) * 100}%`,
            width: `${(bitmap.width / cue.video_width) * 100}%`,
            height: `${(bitmap.height / cue.video_height) * 100}%`,
          }}
        >
          <BitmapCue bitmap={bitmap} />
        </div>
      </div>
    );
  }

  const textStyle: React.CSSProperties | undefined = style
    ? {
        fontFamily: FONT_STACKS[style.font_family] ?? FONT_STACKS.sans,
        fontSize: `calc(clamp(16px, 2.6vw, 34px) * ${style.size_scale})`,
        fontWeight: style.bold ? 600 : 400,
        color: style.text_color,
        background: hexWithOpacity(style.background_color, style.background_opacity),
        textShadow: style.outline ? "0 1px 3px rgba(0, 0, 0, 0.8)" : "none",
      }
    : undefined;

  return (
    <div
      className="subtitle-text-layer"
      style={style ? { paddingBottom: `${style.bottom_offset}px` } : undefined}
    >
      <p className="subtitle-text" style={textStyle}>
        {cue.text}
      </p>
    </div>
  );
}
