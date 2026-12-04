import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";

interface PreviewFrame {
  rgba_base64: string;
  width: number;
  height: number;
  seconds: number;
}

function formatTime(seconds: number): string {
  const total = Math.max(0, Math.floor(seconds));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const rest = String(total % 60).padStart(2, "0");
  return hours > 0 ? `${hours}:${String(minutes).padStart(2, "0")}:${rest}` : `${String(minutes).padStart(2, "0")}:${rest}`;
}

/** The thumbnail shown above the scrubber while hovering it. */
export function SeekPreview() {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [seconds, setSeconds] = useState(0);
  const [aspect, setAspect] = useState(16 / 9);

  useEffect(() => {
    document.documentElement.classList.add("overlay-window");
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<PreviewFrame>("preview:frame", (event) => {
      const frame = event.payload;
      const element = canvas.current;
      const context = element?.getContext("2d");
      if (!element || !context) {
        return;
      }
      const binary = atob(frame.rgba_base64);
      const pixels = new Uint8ClampedArray(binary.length);
      for (let index = 0; index < binary.length; index += 1) {
        pixels[index] = binary.charCodeAt(index);
      }
      element.width = frame.width;
      element.height = frame.height;
      context.putImageData(new ImageData(pixels, frame.width, frame.height), 0, 0);
      setAspect(frame.width / frame.height);
      setSeconds(frame.seconds);
    }).then((dispose) => (disposed ? dispose() : (unlisten = dispose)));
    return () => {
      disposed = true;
      unlisten?.();
      document.documentElement.classList.remove("overlay-window");
    };
  }, []);

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden rounded-[10px] border border-white/20 bg-black">
      <canvas ref={canvas} className="block w-full" style={{ aspectRatio: aspect }} />
      <div className="flex flex-1 items-center justify-center bg-[#1c1c1e] text-[12px] font-medium tabular-nums text-white">
        {formatTime(seconds)}
      </div>
    </div>
  );
}
