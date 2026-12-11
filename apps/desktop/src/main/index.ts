import { join, resolve } from "node:path";

import { app, BrowserWindow, dialog, ipcMain } from "electron";
import { electronApp, is, optimizer } from "@electron-toolkit/utils";
import { getDefaultMpvIpcPath } from "./player";
import { startPlayer, type PlayerHandle } from "./player/ipc";
import { AppStateHub } from "./app-state";
import { serveRenderers } from "./renderers";
import { LibraryDatabaseError, resetLibrary, startApp, type AppOptions } from "./app";
import { guardIpc } from "./app-page";
import { appUpdates, initializeAutoUpdater, publishAppUpdates } from "./app-updater";
import { publishSyncSettings } from "./sync-settings";
import { handleCoverProtocol, registerCoverScheme } from "./cover-protocol";
import { startDevBridge } from "./dev-bridge";
import { setApplicationMenu } from "./menu";
import { APP_PAGE_URL, createWindow, setWindowTheme } from "./window";

import { Effect } from "effect";

let player: PlayerHandle | undefined;
let renderers: ReturnType<typeof serveRenderers> | undefined;
let mainApp: Awaited<ReturnType<typeof startApp>> | undefined;

// A second instance would open the same library and fight the first over the queue. Development
// checkouts run side by side on purpose, each with its own library.
const isSecondInstance = !is.dev && !app.requestSingleInstanceLock();
if (isSecondInstance) app.quit();

registerCoverScheme();

// Every handler is registered through this, so that none answers a page other than the app's.
const appIpc = guardIpc(ipcMain, APP_PAGE_URL);

/**
 * Starts main's side of the app, or resolves to nothing when the app has to quit. A library database
 * that cannot be opened is offered for deletion: what it holds is on the server, or is entered again.
 */
async function startAppOrReset(options: AppOptions): Promise<Awaited<ReturnType<typeof startApp>> | undefined> {
  let reset = false;
  for (;;) {
    try {
      if (reset) await resetLibrary(options);
      return await startApp(options);
    } catch (cause) {
      console.error("Failed to start", cause);
      if (!(cause instanceof LibraryDatabaseError)) {
        dialog.showErrorBox("muswag could not start", cause instanceof Error ? cause.message : String(cause));
        return undefined;
      }
      if (!cause.resettable) {
        dialog.showErrorBox("The library database could not be opened", `${cause.databasePath}\n\n${cause.message}`);
        return undefined;
      }
      const { response } = await dialog.showMessageBox({
        type: "error",
        message: "The library database could not be opened",
        detail: `${cause.databasePath}\n\n${cause.message}\n\nResetting permanently deletes unsynced playlist edits, the saved login, this database and downloaded covers. Only data already on the server can be downloaded again.`,
        buttons: ["Reset library", "Quit"],
        defaultId: 1,
        cancelId: 1,
      });
      if (response !== 0) return undefined;
      reset = true;
    }
  }
}

app.on("second-instance", () => {
  const [window] = BrowserWindow.getAllWindows();
  if (!window) return;
  if (window.isMinimized()) window.restore();
  window.focus();
});

app.whenReady().then(async () => {
  if (isSecondInstance) return;
  electronApp.setAppUserModelId("com.muswag.desktop");

  setApplicationMenu();
  app.on("browser-window-created", (_, window) => {
    // Without `zoom` it swallows Cmd/Ctrl+Minus and Cmd/Ctrl+Shift+Equal before the menu sees them.
    optimizer.watchWindowShortcuts(window, { zoom: true });
  });

  const userDataPath = app.getPath("userData");
  // Covers come from the session, which is there once the app has started.
  const serveCover = handleCoverProtocol({ userDataPath, coverPath: async (owner) => mainApp?.coverPath(owner) ?? null });
  // Before any handler is registered: the bridge only knows the handlers registered after it starts.
  const devBridgePort = Number(process.env.MUSWAG_DEV_BRIDGE_PORT);
  if (is.dev && devBridgePort) startDevBridge({ ipcMain: appIpc, port: devBridgePort, serveCover });

  const appState = new AppStateHub();
  renderers = serveRenderers(appIpc, appState);
  publishAppUpdates(appState, join(userDataPath, "update-settings.json"));
  const syncSettings = publishSyncSettings(appState, join(userDataPath, "sync-settings.json"));
  player = startPlayer({
    ipcPath: getDefaultMpvIpcPath(app.getPath("temp")),
    settingsPath: join(userDataPath, "player-settings.json"),
    appState,
  });
  // The library is migrated before any window can ask for it.
  mainApp = await startAppOrReset({
    // A development checkout keeps its library next to itself, so several can run side by side.
    databasePath: is.dev ? resolve("dev-library.db") : join(userDataPath, "library.db"),
    userDataPath,
    searchWorkerPath: join(__dirname, "search-worker.cjs"),
    songIdsWorkerPath: join(__dirname, "song-ids-worker.cjs"),
    ipcMain: appIpc,
    player,
    updates: appUpdates,
    syncSettings,
    setTheme: setWindowTheme,
    appState,
    renderers,
  });
  if (!mainApp) {
    app.quit();
    return;
  }
  createWindow();
  initializeAutoUpdater();
});

app.on("window-all-closed", () => {
  app.quit();
});

let allowQuit = false;
let shutdownStarted = false;
app.on("before-quit", (event) => {
  if (allowQuit) return;
  event.preventDefault();
  if (shutdownStarted) return;
  shutdownStarted = true;
  void Effect.runPromise(
    Effect.gen(function* () {
      // Where playback has got to is read from mpv, so the queue stores it while the player is there.
      // Not for long, as the player comes next.
      yield* Effect.tryPromise(async () => mainApp?.closeQueue()).pipe(
        Effect.timeoutOrElse({ duration: "2 seconds", orElse: () => Effect.logWarning("Storing the playback position took too long") }),
        Effect.catch(() => Effect.logError("Storing the playback position failed")),
      );
      yield* Effect.tryPromise(async () => {
        // The player on its own: mpv is a separate process, and would play on without a window if
        // anything before it failed or ran into the deadline.
        await player?.shutdown().catch((cause) => console.error("Failed to shut the player down", cause));
        await mainApp?.dispose();
        renderers?.dispose();
      });
    }).pipe(
      Effect.timeoutOrElse({ duration: "10 seconds", orElse: () => Effect.logWarning("Desktop shutdown deadline reached") }),
      Effect.catch(() => Effect.logError("Desktop shutdown failed")),
    ),
  ).finally(() => {
    allowQuit = true;
    app.quit();
  });
});
