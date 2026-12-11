import type { PlaylistResolution } from "@muswag/model";
import { useMutation } from "@tanstack/react-query";
import { useState } from "react";
import { Button } from "#/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "#/components/ui/dialog";
import { getErrorMessage } from "#/lib/err";
import { PlaylistActions } from "#/playlists/actions";
import { usePlaylistConflicts } from "#/playlists/queries";

export function PlaylistConflicts() {
  const { data: issues, isError } = usePlaylistConflicts();
  const [open, setOpen] = useState(false);
  const resolve = useMutation({
    mutationFn: ({ id, revision, choice }: { id: string; revision: number; choice: PlaylistResolution }) => PlaylistActions.resolve(id, revision, choice),
    onSuccess: () => setOpen(false),
  });
  if (isError) return <p className="px-2 text-xs text-destructive">Could not check for unsynced edits.</p>;
  if (!issues?.length) return null;
  return (
    <>
      <Button
        size="sm"
        variant="outline"
        onClick={() => {
          resolve.reset();
          setOpen(true);
        }}
      >
        Review unsynced edits ({issues.length})
      </Button>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Unsynced playlist edits</DialogTitle>
            <DialogDescription>
              Sync paused for these playlists. You can save a private copy or discard local edits. If the server refused a request, you can also fix the playlist and retry.
            </DialogDescription>
          </DialogHeader>
          {resolve.isError ? (
            <p role="alert" className="text-sm text-destructive">
              {getErrorMessage(resolve.error, "Could not resolve this playlist.")}
            </p>
          ) : null}
          <div className="max-h-[55vh] space-y-4 overflow-auto">
            {issues.map(({ id, revision, name, message, canCopy, canRetry }) => (
              <section key={id} className="space-y-2">
                <h3 className="text-sm font-medium wrap-anywhere">{name}</h3>
                <p className="text-sm wrap-anywhere text-muted-foreground">{message}</p>
                <div className="flex flex-wrap gap-2">
                  {canRetry ? (
                    <Button size="sm" disabled={resolve.isPending} onClick={() => resolve.mutate({ id, revision, choice: "retry" })}>
                      {canCopy ? "Retry sync" : "Retry deletion"}
                    </Button>
                  ) : null}
                  {canCopy ? (
                    <Button size="sm" disabled={resolve.isPending} onClick={() => resolve.mutate({ id, revision, choice: "copy" })}>
                      Save private copy
                    </Button>
                  ) : null}
                  <Button size="sm" variant="outline" disabled={resolve.isPending} onClick={() => resolve.mutate({ id, revision, choice: "discard" })}>
                    {canCopy ? "Discard local edits" : "Discard pending deletion"}
                  </Button>
                </div>
              </section>
            ))}
          </div>
        </DialogContent>
      </Dialog>
    </>
  );
}
