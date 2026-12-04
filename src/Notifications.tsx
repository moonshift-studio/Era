import { useEffect, useRef, type CSSProperties } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Toaster, toast } from "sonner";

interface NotifyPayload {
  message: string;
  description: string | null;
}

const DURATION_MS = 3500;
// Leaves time for sonner's exit animation before the window is hidden.
const HIDE_DELAY_MS = 600;

/** Toast host for the transparent notification window (shadcn's sonner toaster). */
export function Notifications() {
  const active = useRef(0);
  const hideTimer = useRef<number | undefined>(undefined);

  useEffect(() => {
    document.documentElement.classList.add("overlay-window");
    let disposed = false;
    let unlisten: (() => void) | undefined;

    function settle() {
      active.current = Math.max(0, active.current - 1);
      if (active.current === 0) {
        hideTimer.current = window.setTimeout(() => {
          void invoke("set_notifications_visible", { visible: false }).catch(() => undefined);
        }, HIDE_DELAY_MS);
      }
    }

    void listen<NotifyPayload>("app:notify", (event) => {
      window.clearTimeout(hideTimer.current);
      active.current += 1;
      void invoke("set_notifications_visible", { visible: true })
        .catch(() => undefined)
        .then(() =>
          toast(event.payload.message, {
            description: event.payload.description ?? undefined,
            duration: DURATION_MS,
            onAutoClose: settle,
            onDismiss: settle,
          }),
        );
    }).then((dispose) => (disposed ? dispose() : (unlisten = dispose)));

    return () => {
      disposed = true;
      unlisten?.();
      window.clearTimeout(hideTimer.current);
      document.documentElement.classList.remove("overlay-window");
    };
  }, []);

  return (
    <Toaster
      theme="dark"
      position="top-left"
      offset={0}
      mobileOffset={0}
      visibleToasts={4}
      style={
        {
          "--normal-bg": "#0a0a0a",
          "--normal-text": "#fafafa",
          "--normal-border": "#27272a",
          "--border-radius": "10px",
        } as CSSProperties
      }
    />
  );
}
