import { useEffect, useRef } from "react";
import { listen } from "@tauri-apps/api/event";

/** Must match BAR_COUNT in the native meter. */
const DOT_COUNT = 24;

/** Resting dot size in px (equals the dot width, so rest is a pure circle). */
const DOT_SIZE = 4;

/** How far a dot may grow past its resting size, in px. */
const DOT_TRAVEL = 26;

const IDLE_LEVELS = Array.from({ length: DOT_COUNT }, () => 0);

/**
 * The dot-matrix audio visualizer shown while an audio track is open. Levels
 * stream from the native endpoint meter ~20 times per second; dots update
 * through direct refs so the stream never re-renders the React tree. When
 * playback stops the monitor emits one idle frame and stays silent.
 */
export function AudioVisualizer() {
  const dotRefs = useRef<Array<HTMLSpanElement | null>>([]);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<number[]>("player:levels", (event) => {
      const levels = event.payload;
      if (!Array.isArray(levels)) {
        return;
      }
      for (let index = 0; index < levels.length; index += 1) {
        const dot = dotRefs.current[index];
        if (!dot) {
          continue;
        }
        // Dots scale from the vertical center around their resting circle.
        const height = `${DOT_SIZE + Math.round(levels[index] * DOT_TRAVEL)}px`;
        if (dot.style.height !== height) {
          dot.style.height = height;
        }
      }
    }).then((dispose) => {
      if (disposed) {
        dispose();
      } else {
        unlisten = dispose;
      }
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  return (
    <div className="audio-visualizer" aria-hidden="true">
      {IDLE_LEVELS.map((level, index) => (
        <span
          key={index}
          ref={(node) => {
            dotRefs.current[index] = node;
          }}
          className="audio-visualizer-dot"
          style={{ height: `${DOT_SIZE + Math.round(level * DOT_TRAVEL)}px` }}
        />
      ))}
    </div>
  );
}
