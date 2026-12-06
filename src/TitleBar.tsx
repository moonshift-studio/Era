import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { Film, FolderOpen } from "lucide-react";
import { getCurrentWindow } from "@tauri-apps/api/window";

type ResizeDirection = Parameters<ReturnType<typeof getCurrentWindow>["startResizeDragging"]>[0];

const resizeRegions: { direction: ResizeDirection; className: string }[] = [
  { direction: "North", className: "top-0 left-1 right-1 h-1 cursor-n-resize" },
  { direction: "South", className: "bottom-0 left-1 right-1 h-1 cursor-s-resize" },
  { direction: "East", className: "right-0 top-1 bottom-1 w-1 cursor-e-resize" },
  { direction: "West", className: "left-0 top-1 bottom-1 w-1 cursor-w-resize" },
  { direction: "NorthWest", className: "left-0 top-0 h-1 w-1 cursor-nw-resize" },
  { direction: "NorthEast", className: "right-0 top-0 h-1 w-1 cursor-ne-resize" },
  { direction: "SouthWest", className: "left-0 bottom-0 h-1 w-1 cursor-sw-resize" },
  { direction: "SouthEast", className: "right-0 bottom-0 h-1 w-1 cursor-se-resize" },
];

export default function TitleBar({
  videoTitle,
  onOpen,
  onError,
}: {
  videoTitle: string;
  onOpen: () => void;
  onError: (message: string) => void;
}) {
  const [maximized, setMaximized] = useState(false);
  const [fullscreen, setFullscreen] = useState(false);
  const dynamicRef = useRef(false);

  useEffect(() => {
    document.documentElement.classList.toggle("fullscreen", fullscreen);
  }, [fullscreen]);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<boolean>("player:fullscreen", (event) => {
      dynamicRef.current = event.payload;
      setFullscreen(event.payload);
    }).then((dispose) => (disposed ? dispose() : (unlisten = dispose)));
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    const appWindow = getCurrentWindow();
    let disposed = false;
    let unlisten: (() => void) | undefined;

    function updateMaximized() {
      void Promise.all([appWindow.isMaximized(), appWindow.isFullscreen()]).then(([max, full]) => {
        if (!disposed) {
          setMaximized(max);
          setFullscreen(full || dynamicRef.current);
        }
      }).catch((reason: unknown) => {
        if (!disposed) onError(`Could not read window state: ${String(reason)}`);
      });
    }

    updateMaximized();
    void appWindow.onResized(updateMaximized).then((dispose) => {
      if (disposed) dispose();
      else unlisten = dispose;
    }).catch((reason: unknown) => {
      if (!disposed) onError(`Could not track window state: ${String(reason)}`);
    });

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [onError]);

  function runWindowAction(action: Promise<void>) {
    void action.catch((reason: unknown) => onError(`Window action failed: ${String(reason)}`));
  }

  const windowButton = "flex h-8 w-[46px] shrink-0 cursor-pointer items-center justify-center border-0 rounded-none bg-transparent p-0 text-inherit transition-colors duration-100 hover:bg-[var(--glass-bg-hover)] active:bg-[var(--glass-bg-active)]";

  return (
    <>
      <header
        className={`relative z-10 h-8 w-full select-none items-center justify-between border-b border-[var(--glass-separator)] bg-[var(--glass-bg-sidebar)] text-[var(--glass-text-primary)] ${fullscreen ? "hidden" : "flex"}`}
      >
        <div data-tauri-drag-region className="absolute inset-0" />
        <div className="relative z-10 flex items-center pl-3">
          <button
            type="button"
            className="flex h-7 w-7 cursor-pointer items-center justify-center rounded border-0 bg-transparent p-0 text-inherit hover:bg-[var(--glass-bg-hover)]"
            aria-label="Open media"
            title="Open media"
            onClick={onOpen}
          >
            <FolderOpen size={16} aria-hidden="true" />
          </button>
        </div>
        <div className="pointer-events-none absolute left-1/2 top-1/2 flex max-w-[60%] -translate-x-1/2 -translate-y-1/2 items-center gap-2 overflow-hidden">
          <Film size={16} className="shrink-0" aria-hidden="true" />
          <span className="overflow-hidden text-ellipsis whitespace-nowrap text-xs font-normal">
            {videoTitle ? `Era - ${videoTitle}` : "Era"}
          </span>
        </div>
        <div className="relative z-10 flex h-8">
          <button type="button" className={windowButton} aria-label="Minimize" onClick={() => runWindowAction(getCurrentWindow().minimize())}>
            <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
              <path d="M0 5h10" stroke="currentColor" />
            </svg>
          </button>
          <button type="button" className={windowButton} aria-label={maximized ? "Restore" : "Maximize"} onClick={() => runWindowAction(getCurrentWindow().toggleMaximize())}>
            <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true" fill="none" stroke="currentColor">
              {maximized ? (
                <><rect x="1" y="1" width="6" height="6" /><rect x="3" y="3" width="6" height="6" /></>
              ) : (
                <rect x="1" y="1" width="8" height="8" />
              )}
            </svg>
          </button>
          <button type="button" className={`${windowButton} hover:bg-[#e81123] hover:text-white active:bg-[#c4000f] dark:hover:bg-[#e81123] dark:active:bg-[#c4000f]`} aria-label="Close" onClick={() => runWindowAction(getCurrentWindow().close())}>
            <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
              <path d="M0 0l10 10M10 0L0 10" stroke="currentColor" />
            </svg>
          </button>
        </div>
      </header>
      {!maximized && !fullscreen && resizeRegions.map(({ direction, className }) => (
        <div
          key={direction}
          aria-hidden="true"
          className={`absolute z-30 ${className}`}
          onMouseDown={(event) => {
            if (event.button === 0) {
              event.preventDefault();
              runWindowAction(getCurrentWindow().startResizeDragging(direction));
            }
          }}
        />
      ))}
    </>
  );
}
