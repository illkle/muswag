CREATE TABLE `playlist_attempts` (
	`playlistId` text PRIMARY KEY,
	`revision` integer NOT NULL,
	`attempt` text NOT NULL,
	`confirmed` integer DEFAULT false NOT NULL,
	`issue` text,
	CONSTRAINT `fk_playlist_attempts_playlistId_playlists_id_fk` FOREIGN KEY (`playlistId`) REFERENCES `playlists`(`id`) ON DELETE CASCADE
);
--> statement-breakpoint
CREATE TABLE `playlist_operations` (
	`id` integer PRIMARY KEY,
	`playlistId` text NOT NULL,
	`revision` integer NOT NULL,
	`operation` text NOT NULL,
	CONSTRAINT `fk_playlist_operations_playlistId_playlists_id_fk` FOREIGN KEY (`playlistId`) REFERENCES `playlists`(`id`) ON DELETE CASCADE
);
--> statement-breakpoint
CREATE UNIQUE INDEX `playlist_operations_order` ON `playlist_operations` (`playlistId`,`revision`);
--> statement-breakpoint
-- Existing snapshots cannot tell us whether an outstanding write landed. Keep both versions for review.
INSERT INTO playlist_attempts (playlistId, revision, attempt, issue)
SELECT id, revision, CASE
  WHEN local IS NULL THEN json_object('type','delete')
  WHEN serverId IS NULL THEN json_object('type','create','state',json(local),'knownIds',json_array())
  ELSE json_object('type','update','state',json(local)) END,
  'This playlist had unsynced changes before the upgrade. Check the server before choosing which version to keep.'
FROM playlists WHERE local IS NOT base;
