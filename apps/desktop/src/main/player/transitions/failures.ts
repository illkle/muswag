import type { PlayerSnapshot } from "#shared/commands/player";
import { describeFailure, type EngineError, type PlayerFailure } from "../errors";
import { currentMedia, withPositionAt } from "../model";

type Failure = PlayerFailure | EngineError;

/** An interrupted mutation leaves the mpv queue in an unknown state. A refused command may leave playback healthy. */
export function endsPlayback(error: Failure, operation: string, applying: boolean): boolean {
  if (applying || operation === "Credentials" || operation === "SetBinaryPath" || operation === "ClearBinaryPath") return true;
  switch (error._tag) {
    case "EngineError":
      return error.uncertain || operation === "event" || operation === "engine";
    case "QueueOutOfSync":
      return true;
    default:
      return false;
  }
}

export function failed(state: PlayerSnapshot, failure: Failure, now: number): PlayerSnapshot {
  const media = currentMedia(withPositionAt(state, now));
  const error = describeFailure(failure);
  return {
    ...state,
    playback: media ? { _tag: "Failed", media, reason: failure._tag === "PlaybackFailed" ? "track" : "player" } : { _tag: "Idle" },
    error: media && !error.fix ? { ...error, fix: "retry" } : error,
  };
}

/** A refused command must not hide an error the user can still fix. */
export function reported(state: PlayerSnapshot, failure: Failure): PlayerSnapshot {
  const error = describeFailure(failure);
  return { ...state, error: state.error?.fix && !error.fix ? state.error : error };
}
