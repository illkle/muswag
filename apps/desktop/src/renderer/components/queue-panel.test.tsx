// @vitest-environment jsdom

import { songRow } from "@muswag/model";
import { cleanup, createEvent, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

import type { QueueView } from "#shared/queue-state";
import { TOP_HEIGHT } from "#shared/layout";
import { NO_PAGE, pageFor, queueRows } from "#/components/queue-panel-rows";

const mocks = vi.hoisted(() => ({
  select: vi.fn(async () => {}),
  removeQueued: vi.fn(async () => {}),
  moveQueued: vi.fn(async () => {}),
  enqueue: vi.fn(async () => {}),
  readIds: vi.fn(),
  usePage: vi.fn(),
  refetch: vi.fn(),
  failure: vi.fn(),
}));

vi.mock("@tanstack/react-router", () => ({
  useElementScrollRestoration: () => undefined,
  Link: ({ children }: { children?: React.ReactNode }) => <span>{children}</span>,
}));
vi.mock("#/player/hooks", () => ({ usePlayerStatus: () => "playing" }));
vi.mock("#/library/album-cover-art", () => ({ useAlbumCoverArt: () => null }));
vi.mock("#/library/actions", () => ({ LibraryActions: {} }));
vi.mock("#/data/main-read", () => ({ useMainRead: () => ({ data: "An album" }) }));
vi.mock("#/lib/notify", () => ({ failureNotice: () => mocks.failure }));
vi.mock("#/queue/unplayable", () => ({ useSongIsUnplayable: () => false }));
vi.mock("#/components/track-list/track-menu", () => ({ TrackMenuAddItems: () => null }));
vi.mock("#/queue/queue", () => ({
  useQueueManagerState: () => state,
  QueueActions: mocks,
  useQueuePage: mocks.usePage,
  readQueueIds: mocks.readIds,
}));

localStorage.setItem("muswag-queue-panel-open", "true");
const { QueuePanel } = await import("#/components/queue-panel");

// Every manual occurrence is the same song. Only the occurrence key distinguishes its copies.
const track = songRow({ id: "same", title: "Repeated song" });
const manual = (index: number) => ({ key: `u:${index}`, track });
const page = (offset: number, limit: number) => Array.from({ length: limit }, (_, index) => manual(offset + index));
function queue(total: number, head = 3): QueueView {
  const current = { key: "album:0", track: songRow({ id: "playing", title: "Here" }), offset: 0 };
  return {
    nowPlaying: { ...current, origin: "source" },
    userQueue: page(0, Math.min(head, total)),
    userQueueTotal: total,
    revision: 42,
    source: {
      ref: { type: "album", albumId: "a" },
      window: {
        cursor: { type: "item", key: current.key, offset: 0 },
        previous: [],
        current,
        next: [{ key: "album:1", track: songRow({ id: "later", title: "After queue" }), offset: 1 }],
        hasMore: true,
      },
    },
  };
}
let state: QueueView;
const row = (key: string) => document.querySelector<HTMLElement>(`[data-track-key="${key}"]`)!;

beforeAll(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as never;
  for (const [key, value] of Object.entries({ clientHeight: 600, clientWidth: 320, offsetHeight: 600, scrollHeight: 10_000_000 })) {
    Object.defineProperty(HTMLElement.prototype, key, { configurable: true, value });
  }
});
beforeEach(() => {
  vi.clearAllMocks();
  state = queue(4);
  mocks.usePage.mockImplementation((offset: number, limit: number) => ({ data: page(offset, limit), isError: false, refetch: mocks.refetch }));
  mocks.readIds.mockImplementation(async (offset: number, limit: number, _revision: number, field: "song" | "key") =>
    page(offset, limit).map((entry) => (field === "song" ? entry.track.id : entry.key)),
  );
});
afterEach(cleanup);

describe("manual queue pagination", () => {
  it("uses the supplied head for short lists and limits deep reads to a small window", () => {
    expect(pageFor(queue(3), 0, 5)).toEqual(NO_PAGE);
    const large = queue(100_000, 30);
    expect(pageFor(large, 0, 28)).toEqual(NO_PAGE);
    const request = pageFor(large, 80_000, 80_030);
    expect(request.offset).toBeGreaterThan(79_800);
    expect(request.offset).toBeLessThan(80_000);
    expect(request.limit).toBeLessThanOrEqual(512);
    expect(request.offset + request.limit).toBeGreaterThan(80_030);
    expect(pageFor(large, 100_001, 100_002)).toEqual(NO_PAGE);
  });

  it("resolves selected occurrences lazily in pages and preserves the source and duplicate songs separately", async () => {
    const { rows, queued } = queueRows(queue(2000), "Album", { offset: 1200, limit: 128 }, page(1200, 128), vi.fn());
    const all = rows.selection!([{ start: 0, end: 2002 }]);
    expect(all.count).toBe(2002);
    expect(all.items).toHaveLength(133);
    expect(all.movable?.count).toBe(2000);
    expect(mocks.readIds).not.toHaveBeenCalled();
    expect(await all.movable!.keys()).toEqual(page(0, 2000).map((e) => e.key));
    expect(await all.songIds()).toEqual(["playing", ...Array(2000).fill("same"), "later"]);
    for (const [, limit, revision] of mocks.readIds.mock.calls) {
      expect(limit).toBeLessThanOrEqual(512);
      expect(revision).toBe(42);
    }
    expect(await queued.keyBefore(queued.start + 845)).toBe("u:845");
    expect(await queued.keyBefore(queued.end)).toBeNull();
    const mixed = rows.selection!([
      { start: 0, end: 2 },
      { start: 103, end: 105 },
      { start: 2001, end: 2002 },
    ]);
    expect(await mixed.movable!.keys()).toEqual(["u:0", "u:102", "u:103"]);
    expect(await mixed.songIds()).toEqual(["playing", "same", "same", "same", "later"]);
  });

  it("rejects a stale or truncated page instead of moving a different occurrence", async () => {
    const { rows, queued } = queueRows(queue(1000), null, NO_PAGE, undefined, vi.fn());
    const selection = rows.selection!([{ start: 1, end: 501 }]);
    mocks.readIds.mockRejectedValueOnce(new Error("Stale revision"));
    await expect(selection.movable!.keys()).rejects.toThrow("Stale revision");
    mocks.readIds.mockResolvedValueOnce([]);
    await expect(queued.keyBefore(queued.start + 50)).rejects.toThrow("queue changed");
  });
});

describe("QueuePanel", () => {
  it("renders headings outside the selection, keeps repeated songs independently playable and removes only manual entries", async () => {
    render(<QueuePanel />);
    const list = screen.getByRole("grid");
    expect(screen.getByText("Now playing")).toBeTruthy();
    expect(screen.getByText("Next in queue")).toBeTruthy();
    expect(screen.getByText("Next from An album")).toBeTruthy();
    expect(screen.getByText(/More tracks load/)).toBeTruthy();
    expect(row("now:album:0").hasAttribute("data-playing")).toBe(true);
    fireEvent.doubleClick(row("user:u:3"));
    expect(mocks.select).toHaveBeenCalledWith("u:3");
    fireEvent.keyDown(list, { key: "a", metaKey: true });
    fireEvent.contextMenu(row("user:u:0"));
    fireEvent.click(await screen.findByText("Remove from queue"));
    await waitFor(() => expect(mocks.removeQueued).toHaveBeenCalledWith(["u:0", "u:1", "u:2", "u:3"]));
  });

  it("resolves every queued occurrence for select all only when removal is requested", async () => {
    state = queue(1500);
    render(<QueuePanel />);
    fireEvent.keyDown(screen.getByRole("grid"), { key: "a", ctrlKey: true });
    fireEvent.contextMenu(row("user:u:1"));
    const remove = await screen.findByText("Remove from queue");
    expect(mocks.readIds).not.toHaveBeenCalled();
    fireEvent.click(remove);
    await waitFor(() => expect(mocks.removeQueued).toHaveBeenCalledWith(page(0, 1500).map((entry) => entry.key)));
  });

  it("keeps overlapping tracks while the next page loads and discards them on a new revision", async () => {
    state = queue(1000);
    mocks.usePage.mockImplementation((offset: number, limit: number) => ({ data: offset === 0 && state.revision === 42 ? page(offset, limit) : undefined }));
    const view = render(<QueuePanel />);
    const list = screen.getByRole("grid");
    fireEvent.scroll(list, { target: { scrollTop: TOP_HEIGHT + 40 + 48 + 40 + 150 * 48 } });
    await waitFor(() => expect(mocks.usePage).toHaveBeenCalledWith(128, 256));
    expect(row("user:u:150")).toBeTruthy();
    state = { ...state, revision: 43 };
    view.rerender(<QueuePanel />);
    expect(row("user:u:150")).toBeNull();
  });

  it("loads a distant viewport and jumps straight to a manual occurrence without reading the whole queue", async () => {
    state = queue(100_000, 30);
    render(<QueuePanel />);
    const list = screen.getByRole("grid");
    expect(list.getAttribute("aria-rowcount")).toBe("100006");
    expect(row("user:u:80000")).toBeNull();
    fireEvent.scroll(list, { target: { scrollTop: TOP_HEIGHT + 40 + 48 + 40 + 80_000 * 48 } });
    await waitFor(() => expect(row("user:u:80000")).toBeTruthy());
    fireEvent.doubleClick(row("user:u:80000"));
    expect(mocks.select).toHaveBeenCalledWith("u:80000");
    for (const [, limit] of mocks.usePage.mock.calls) expect(limit).toBeLessThanOrEqual(512);
    expect(mocks.readIds).not.toHaveBeenCalled();
    expect(document.querySelectorAll("[data-track-key]").length).toBeLessThan(50);
  });

  it("moves an offscreen selection by occurrence before the correct row across page boundaries", async () => {
    state = queue(1000);
    render(<QueuePanel />);
    const list = screen.getByRole("grid");
    fireEvent.click(row("user:u:0"));
    const top = TOP_HEIGHT + 40 + 48 + 40;
    fireEvent.scroll(list, { target: { scrollTop: top + 600 * 48 } });
    await waitFor(() => expect(row("user:u:600")).toBeTruthy());
    fireEvent.click(row("user:u:600"), { shiftKey: true });
    const dataTransfer = { types: [] as string[], setData: (type: string) => dataTransfer.types.push(type), setDragImage: () => {}, clearData: () => {}, effectAllowed: "", dropEffect: "" };
    fireEvent.dragStart(row("user:u:600"), { dataTransfer });
    expect(mocks.readIds).not.toHaveBeenCalled();
    fireEvent(list, Object.defineProperty(createEvent.drop(list, { dataTransfer }), "clientY", { value: 5 * 48 + 1 }));
    await waitFor(() =>
      expect(mocks.moveQueued).toHaveBeenCalledWith(
        page(0, 601).map((entry) => entry.key),
        "u:605",
      ),
    );
    expect(mocks.enqueue).not.toHaveBeenCalled();
  });

  it("clears a positional selection on reorder even if the total did not change", () => {
    const view = render(<QueuePanel />);
    fireEvent.click(row("user:u:1"));
    expect(row("user:u:1").hasAttribute("data-selected")).toBe(true);
    state = { ...state, revision: 43 };
    view.rerender(<QueuePanel />);
    expect(row("user:u:1").hasAttribute("data-selected")).toBe(false);
  });

  it("keeps the head usable on an error and retries the failed page", () => {
    state = queue(500);
    mocks.usePage.mockImplementation((_offset: number, limit: number) => ({ isError: limit > 0, refetch: mocks.refetch }));
    render(<QueuePanel />);
    fireEvent.doubleClick(row("user:u:0"));
    expect(mocks.select).toHaveBeenCalledWith("u:0");
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(mocks.refetch).toHaveBeenCalledOnce();
  });
});
