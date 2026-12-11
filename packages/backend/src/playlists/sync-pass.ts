import { Effect } from "effect";
import type { SubsonicApiService, SubsonicClientError } from "../api/subsonic-api.js";
import type { Database } from "../db/database.js";
import { execute } from "./executor.js";
import { pull } from "./pull.js";
import { fetchSnapshot } from "./remote.js";

export function syncPass(db: Database, api: SubsonicApiService, concurrency: number, full: boolean) {
  return Effect.gen(function* () {
    const snapshot = yield* fetchSnapshot(db, api, concurrency, full);
    const plans = yield* pull(db, snapshot);
    let failure: SubsonicClientError | undefined = snapshot.failures[0];
    const verify = new Set<string>();
    for (const next of plans) {
      const plan = next.attempt.type === "create" ? { ...next, attempt: { ...next.attempt, knownIds: [...snapshot.ids] } } : next;
      if (plan.expected) verify.add(plan.expected.id);
      const id = yield* execute(db, api, plan).pipe(
        Effect.catchTag(["HttpClientError", "SubsonicApiError", "SubsonicDecodeError", "SubsonicHttpError"], (error) => {
          failure ??= error;
          return Effect.succeed(null);
        }),
      );
      if (id) {
        snapshot.ids.add(id);
        verify.add(id);
      }
    }
    let needsRerun = false;
    if (plans.length) {
      const checked = yield* fetchSnapshot(db, api, concurrency, false, verify);
      failure ??= checked.failures[0];
      needsRerun = (yield* pull(db, checked)).length > 0;
    }
    if (failure) return yield* failure;
    return { needsRerun };
  });
}
