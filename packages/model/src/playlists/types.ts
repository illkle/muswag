export interface PlaylistEntry {
  id: string;
  songId: string;
}

/** The fields a user can edit and the server stores for us. */
export interface PlaylistDetails {
  name: string;
  comment: string;
  public: boolean;
}

export interface PlaylistState extends PlaylistDetails {
  readonly: boolean;
  entries: PlaylistEntry[];
  owner?: string;
  created?: string;
  changed?: string;
  duration?: number;
  coverArt?: string;
  allowedUser?: string[];
  validUntil?: string;
}

export interface PlaylistRecord {
  id: string;
  serverId: string | null;
  /** Last state known to be on the server. `null` until the first successful push or pull. */
  base: PlaylistState | null;
  /** `null` is a tombstone awaiting deletion on the server. */
  local: PlaylistState | null;
  revision: number;
}

/** The server's view of a playlist. It has no entry ids, only an ordered list of songs. */
export type RemotePlaylist = Omit<PlaylistState, "entries"> & {
  id: string;
  songIds: string[];
};

/** Persisted user intent. Entry ids distinguish two occurrences of the same song. */
export type PlaylistOperation =
  | { type: "create"; state: PlaylistState }
  | { type: "details"; patch: Partial<PlaylistDetails> }
  | { type: "insert"; entries: PlaylistEntry[]; before: string | null }
  | { type: "remove"; ids: string[] }
  | { type: "move"; ids: string[]; before: string | null }
  | { type: "delete" };

/** A write whose outcome must be checked before submitting another one. The prior version is playlists.base. */
export type PlaylistAttempt = { refused?: true } & ({ type: "create"; state: PlaylistState; knownIds: string[] } | { type: "update"; state: PlaylistState } | { type: "delete" });

export type PlaylistResolution = "retry" | "copy" | "discard";

export type PlaylistConflict = {
  id: string;
  revision: number;
  name: string;
  message: string;
  canCopy: boolean;
  canRetry: boolean;
};

export type PlaylistSummary = PlaylistDetails & {
  id: string;
  songCount: number;
  readonly: boolean;
  owner: string | null;
  pending: boolean;
};
