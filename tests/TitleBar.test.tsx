// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import TitleBar from "../src/TitleBar";

const windowApi = vi.hoisted(() => ({
  isMaximized: vi.fn(),
  isFullscreen: vi.fn(),
  onResized: vi.fn(),
  minimize: vi.fn(),
  toggleMaximize: vi.fn(),
  close: vi.fn(),
  startResizeDragging: vi.fn(),
}));

vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => windowApi,
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(vi.fn())),
}));

beforeEach(() => {
  windowApi.isMaximized.mockResolvedValue(false);
  windowApi.isFullscreen.mockResolvedValue(false);
  windowApi.onResized.mockResolvedValue(vi.fn());
  windowApi.minimize.mockResolvedValue(undefined);
  windowApi.toggleMaximize.mockResolvedValue(undefined);
  windowApi.close.mockResolvedValue(undefined);
  windowApi.startResizeDragging.mockResolvedValue(undefined);
});

afterEach(() => {
  cleanup();
  vi.resetAllMocks();
});

describe("title bar interactions", () => {
  it("keeps its buttons outside the Tauri drag region and calls their actions", () => {
    const onOpen = vi.fn();
    const onError = vi.fn();
    const { container } = render(<TitleBar videoTitle="" onOpen={onOpen} onError={onError} />);

    expect(container.querySelector("[data-tauri-drag-region]")).not.toBeNull();
    for (const name of ["Open video", "Minimize", "Maximize", "Close"]) {
      expect(screen.getByRole("button", { name }).closest("[data-tauri-drag-region]")).toBeNull();
      fireEvent.click(screen.getByRole("button", { name }));
    }

    expect(onOpen).toHaveBeenCalledOnce();
    expect(windowApi.minimize).toHaveBeenCalledOnce();
    expect(windowApi.toggleMaximize).toHaveBeenCalledOnce();
    expect(windowApi.close).toHaveBeenCalledOnce();
    expect(onError).not.toHaveBeenCalled();
  });

  it("starts edge resizing and updates the restore button after a window resize", async () => {
    const { container } = render(<TitleBar videoTitle="" onOpen={vi.fn()} onError={vi.fn()} />);
    const corner = container.querySelector(".cursor-se-resize");
    expect(corner).not.toBeNull();
    fireEvent.mouseDown(corner!, { button: 0 });
    expect(windowApi.startResizeDragging).toHaveBeenCalledWith("SouthEast");

    await waitFor(() => expect(windowApi.onResized).toHaveBeenCalled());
    windowApi.isMaximized.mockResolvedValue(true);
    windowApi.onResized.mock.calls[0][0]();
    await screen.findByRole("button", { name: "Restore" });
    expect(container.querySelector(".cursor-se-resize")).toBeNull();
  });

  it("reports failed window commands", async () => {
    const onError = vi.fn();
    windowApi.minimize.mockRejectedValue(new Error("minimize denied"));
    render(<TitleBar videoTitle="" onOpen={vi.fn()} onError={onError} />);

    fireEvent.click(screen.getByRole("button", { name: "Minimize" }));
    await waitFor(() => expect(onError).toHaveBeenCalledWith("Window action failed: Error: minimize denied"));
  });
});
