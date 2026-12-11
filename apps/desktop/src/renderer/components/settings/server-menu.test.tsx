// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { ComponentProps, ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { LibrarySyncStatus } from "@muswag/model";

import type { BinaryState } from "#shared/commands/player";

const mocks = vi.hoisted(() => ({
  logout: vi.fn<(discard?: boolean) => Promise<void>>(),
  syncPlaylists: vi.fn(),
  openMpvDialog: vi.fn(),
  playerError: null as string | null,
  librarySync: { running: false, progress: null, error: null, lastSyncedAt: null } as LibrarySyncStatus,
  binary: { _tag: "Ready", path: "/opt/homebrew/bin/mpv", source: "well-known", version: "0.40.0" } as BinaryState,
  sync: vi.fn<() => Promise<void>>(),
  user: { id: 1, password: "secret", url: "https://music.example.com/", username: "tester" } as { id: number; password: string; url: string; username: string } | undefined,
}));

vi.mock("#/playlists/actions", () => ({ PlaylistActions: { syncNow: mocks.syncPlaylists } }));
vi.mock("#/session/session", () => ({
  Session: { logout: mocks.logout },
  useUser: () => ({ data: mocks.user }),
}));

vi.mock("#/library/actions", () => ({
  LibraryActions: { sync: mocks.sync },
}));

vi.mock("#/library/queries", async (importOriginal) => ({
  ...(await importOriginal<typeof import("#/library/queries")>()),
  useLibrarySyncStatus: () => mocks.librarySync,
  useSyncSettings: () => ({ syncAfter: { amount: 1, unit: "weeks" } }),
}));

vi.mock("#/player/hooks", () => ({
  usePlayerError: () => (mocks.playerError ? { message: mocks.playerError, fix: null } : null),
  usePlayerMpvBinary: () => mocks.binary,
}));

// The update state is what main publishes, and a test has no main.
vi.mock("#/data/app-state", () => ({ appState: {} }));

vi.mock("#/updates/app-update", async (importOriginal) => ({
  ...(await importOriginal<typeof import("#/updates/app-update")>()),
  useAppUpdate: () => ({
    canCheck: true,
    currentVersion: "1.2.3",
    error: null,
    latestVersion: "1.3.0",
    lastCheckedAt: null,
    progressPercent: 40,
    status: "downloading" as const,
  }),
}));

// Render the menu inline so the popup contents are assertable without opening a portal.
vi.mock("#/components/ui/menu", () => ({
  Menu: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  MenuContent: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  MenuItem: ({ closeOnClick: _closeOnClick, ...props }: ComponentProps<"button"> & { closeOnClick?: boolean }) => <button {...props} />,
  MenuSeparator: () => <hr />,
  MenuTrigger: ({ render }: { render: ReactNode }) => render,
}));

vi.mock("#/components/ui/sidebar", () => ({
  SidebarMenuButton: (props: ComponentProps<"button">) => <button {...props} />,
}));

vi.mock("#/components/settings/theme-switcher", () => ({
  ThemeMenuControl: () => <div>theme control</div>,
}));

vi.mock("#/components/settings/mpv-info-dialog", () => ({
  openMpvDialog: mocks.openMpvDialog,
  mpvStatusLabels: { Checking: "Checking", Ready: "Available", Unavailable: "Not installed" },
  readUnavailable: () => ({ version: null, verdict: "Not installed", detail: null }),
}));
vi.mock("#/components/settings/app-update-dialog", () => ({ AppUpdateDialog: () => null }));

import { ServerMenu } from "./server-menu";

function renderServerMenu() {
  const queryClient = new QueryClient({ defaultOptions: { mutations: { retry: false } } });
  return render(
    <QueryClientProvider client={queryClient}>
      <ServerMenu />
    </QueryClientProvider>,
  );
}

describe("ServerMenu", () => {
  // Vitest globals are disabled in this project, so React Testing Library cannot auto-clean.
  afterEach(() => {
    cleanup();
  });

  beforeEach(() => {
    mocks.logout.mockReset().mockResolvedValue(undefined);
    mocks.sync.mockReset().mockResolvedValue(undefined);
    mocks.playerError = null;
    mocks.librarySync = { running: false, progress: null, error: null, lastSyncedAt: null };
    mocks.binary = { _tag: "Ready", path: "/opt/homebrew/bin/mpv", source: "well-known", version: "0.40.0" };
  });

  it("names the server on the button and gathers the settings behind it", () => {
    renderServerMenu();

    expect(screen.getByRole("button", { name: "music.example.com, server and app settings" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Sync library" })).toBeTruthy();
    expect(screen.getByText("Playback engine")).toBeTruthy();
    expect(screen.getByText("Updates")).toBeTruthy();
    expect(screen.getByText("40%")).toBeTruthy();
    expect(screen.getByText("theme control")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Log out…" })).toBeTruthy();
  });

  it("syncs the library from the menu, and has one item to sync with", async () => {
    renderServerMenu();

    fireEvent.click(screen.getByRole("button", { name: "Sync library" }));
    await waitFor(() => expect(mocks.sync).toHaveBeenCalledTimes(1));
    expect(screen.queryByRole("button", { name: "Sync everything again" })).toBeNull();
    expect(screen.getByRole("button", { name: "Library sync settings" })).toBeTruthy();
  });

  it("says when the library was last synced, and how far a running sync has got", () => {
    mocks.librarySync = { running: false, progress: null, error: null, lastSyncedAt: new Date(Date.now() - 5 * 60_000).toISOString() };
    renderServerMenu();
    expect(screen.getByRole("button", { name: /^Sync library/ }).textContent).toContain("5m ago");
    cleanup();

    mocks.librarySync = { running: true, progress: { done: 30, total: 120 }, error: null, lastSyncedAt: null };
    renderServerMenu();
    expect(screen.getByRole("button", { name: /^Syncing…\s*25%$/ })).toBeTruthy();
  });

  it("shows a sync running in main that this menu did not start, and does not start another", () => {
    mocks.librarySync = { running: true, progress: null, error: null, lastSyncedAt: null };

    renderServerMenu();

    expect(screen.getByRole("button", { name: "music.example.com, server and app settings, syncing" })).toBeTruthy();
    const syncItem = screen.getByRole("button", { name: "Syncing…" }) as HTMLButtonElement;
    expect(syncItem.disabled).toBe(true);
    fireEvent.click(syncItem);
    expect(mocks.sync).not.toHaveBeenCalled();
  });

  it("says why the last sync failed, until another one runs", () => {
    mocks.librarySync = { running: false, progress: null, error: "Unable to reach the server", lastSyncedAt: null };
    renderServerMenu();
    expect(screen.getByRole("alert").textContent).toBe("Last sync failed: Unable to reach the server");
    cleanup();

    mocks.librarySync = { running: true, progress: null, error: "Unable to reach the server", lastSyncedAt: null };
    renderServerMenu();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("raises an alert on the button, and says it on the mpv row, when playback is unavailable", () => {
    mocks.binary = { _tag: "Unavailable", message: "mpv was not found. Install it, or select its executable.", options: [], searched: [] };

    renderServerMenu();

    const trigger = screen.getByRole("button", { name: "music.example.com, server and app settings, playback engine unavailable" });
    expect(trigger.className).toContain("bg-destructive/10");

    // The button is tinted; the row inside only carries the red icon and value, so the alert is loud once.
    const mpvRow = screen.getByText("Playback engine").closest("button");
    expect(mpvRow?.className).not.toContain("bg-destructive/10");
    expect(screen.getByText("Not installed")).toBeTruthy();
  });

  it("raises the same alert for an error of playback while mpv itself is fine", () => {
    mocks.playerError = "The track could not be played after retrying.";

    renderServerMenu();

    expect(screen.getByRole("button", { name: "music.example.com, server and app settings, playback engine unavailable" })).toBeTruthy();
    expect(screen.getByText("Failed")).toBeTruthy();
  });

  it("logs out only once it is confirmed that the library will be removed", async () => {
    renderServerMenu();

    fireEvent.click(screen.getByRole("button", { name: "Log out…" }));
    const dialog = await screen.findByRole("dialog");
    expect(dialog.textContent).toContain("clears the library and queue on this computer");
    expect(mocks.logout).not.toHaveBeenCalled();

    fireEvent.click(within(dialog).getByRole("button", { name: "Log out" }));
    await waitFor(() => expect(mocks.logout).toHaveBeenCalledOnce());
  });

  it("rechecks pending edits after sync and only discards them on explicit confirmation", async () => {
    const error = Object.assign(new Error("Unsynced edits"), { name: "PendingPlaylistChanges" });
    mocks.logout.mockRejectedValueOnce(error).mockRejectedValueOnce(error);
    renderServerMenu();
    fireEvent.click(screen.getByRole("button", { name: "Log out…" }));
    const dialog = within(await screen.findByRole("dialog"));
    fireEvent.click(dialog.getByRole("button", { name: "Log out" }));
    fireEvent.click(await dialog.findByRole("button", { name: "Sync and log out" }));
    await waitFor(() => expect(mocks.logout).toHaveBeenCalledTimes(2));
    expect(mocks.syncPlaylists).toHaveBeenCalledOnce();
    expect(mocks.logout.mock.calls).toEqual([[], []]);
    fireEvent.click(await dialog.findByRole("button", { name: "Discard edits and log out" }));
    await waitFor(() => expect(mocks.logout).toHaveBeenLastCalledWith(true));
  });

  it("does not log out when the confirmation is cancelled", async () => {
    renderServerMenu();

    fireEvent.click(screen.getByRole("button", { name: "Log out…" }));
    fireEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Cancel" }));

    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(mocks.logout).not.toHaveBeenCalled();
  });

  it("says why logging out failed", async () => {
    mocks.logout.mockRejectedValue(new Error("The library could not be deleted"));
    renderServerMenu();

    fireEvent.click(screen.getByRole("button", { name: "Log out…" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Log out" }));

    await waitFor(() => expect(within(dialog).getByText("The library could not be deleted")).toBeTruthy());
  });
});
