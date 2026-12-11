# Playlist sync

Each session owns one worker. Startup, manual sync and retries read every playlist. Edits and the periodic timer can reuse clean snapshots when the listing is unchanged. The worker always reads a dirty playlist before writing to it. Failed or incomplete detail reads leave the playlist alone.

## What survives a restart

| SQLite state          | Meaning                                                                                              |
| --------------------- | ---------------------------------------------------------------------------------------------------- |
| `playlists.base`      | Last server view, with local occurrence IDs                                                          |
| `playlists.local`     | Current view for playback and editing. A null value means pending deletion                           |
| `playlist_operations` | Unacknowledged edits in revision order, including offline creation                                   |
| `playlist_attempts`   | One outstanding request per playlist, its revision, intended result and any problem requiring review |

A command updates the local view and appends its operation in one transaction. Saving several details produces one revision. A rollback publishes nothing. Network requests always run outside the transaction.

## A sync pass

1. `remote.ts` fetches the listing and playlist details with bounded concurrency. `pull.ts` then reads the journal and snapshots together. It can see edits that arrived during the fetch.
2. `reconcile.ts` matches repeated songs in order. `operations.ts` replays edits by occurrence ID. A remote removal wins over a move. An insertion whose anchor disappeared goes to the end. Local metadata changes win on the fields the user edited.
3. `planner.ts` sends the smallest applicable edit. A reorder may require replacing all entries. `executor.ts` checks the server version again before changing entries or deleting, checks the local revision, and records the attempt before sending. A successful create stores the server ID before patching visibility or comment.
4. `sync-pass.ts` reads back writes. A matching sequence inherits the submitted occurrence IDs. Reconciliation retires only the covered revisions, keeps any outstanding metadata patch and replays later edits. An accepted comment can disappear on a server that omits comments, such as LMS.
5. The scheduler retries transient failures with backoff. An issue pauses that playlist across restarts. Other playlists can still sync. Logout and account replacement check for both operations and attempts before clearing playback or local data.

## Uncertain outcomes

A lost reply can mean the server applied the write. Never resend a create based on its name alone. Recovery requires one previously unseen, writable, unclaimed server ID with the intended name and exact ordered song IDs. Two drafts competing for that ID both need review. A partial read reserves candidate IDs until a complete read.

Subsonic provides neither idempotency keys nor conditional writes. A concurrent identical create can be indistinguishable from our own. Another client can also write between the final check and the mutation. A divergent read-back, ambiguous create, or remote deletion with local edits goes to review. A definite refusal allows a corrected retry. Copy and discard leave the server original untouched. Resolution checks the local revision again.

Run `pnpm test` and `pnpm test:integration` from the workspace root. The latter exercises Navidrome, gonic and LMS, including loss of replies after real writes.
