// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, expect, it, vi } from "vitest";
import { PlaylistConflicts } from "./playlist-conflicts";

const resolve = vi.hoisted(() => vi.fn());
vi.mock("#/playlists/actions", () => ({ PlaylistActions: { resolve } }));
vi.mock("#/playlists/queries", () => ({
  usePlaylistConflicts: () => ({
    data: [
      { id: "draft", name: "Draft", revision: 2, message: "Write refused", canCopy: true },
      { id: "deleted", name: "Deleted", revision: 3, message: "Delete refused", canCopy: false },
    ],
  }),
}));
afterEach(cleanup);

it("offers copies only for retained edits, reports stale choices and can discard a tombstone", async () => {
  resolve.mockRejectedValueOnce(new Error("Review again"));
  render(
    <QueryClientProvider client={new QueryClient()}>
      <PlaylistConflicts />
    </QueryClientProvider>,
  );
  fireEvent.click(screen.getByRole("button", { name: /Review unsynced edits/ }));
  fireEvent.click(await screen.findByRole("button", { name: "Save private copy" }));
  expect((await screen.findByRole("alert")).textContent).toBe("Review again");
  expect(resolve).toHaveBeenCalledWith("draft", 2, "copy");
  fireEvent.click(screen.getByRole("button", { name: "Discard pending deletion" }));
  await waitFor(() => expect(resolve).toHaveBeenCalledWith("deleted", 3, "discard"));
});
