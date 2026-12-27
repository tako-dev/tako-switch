import assert from "node:assert/strict";

// Mock minimal browser & Tauri IPC runtime to verify caching, dedupe, force bypass,
// subscriber broadcast, and epoch-based stale-response rejection.
const origWindow = globalThis.window;
const origIsTauri = globalThis.isTauri;
const origInternals = globalThis.__TAURI_INTERNALS__;
const invokeCalls = [];
let nextInvokeImpl = null;

globalThis.isTauri = true;
const mockInternals = {
  invoke: async (cmd, args) => {
    invokeCalls.push({ cmd, args });
    if (nextInvokeImpl) {
      return nextInvokeImpl(cmd, args);
    }
    return {
      deviceId: "dev-ipc-1",
      deviceName: "TestMac",
      platform: "macos",
      hubAllowed: true,
      bindStatus: "active",
      online: true,
      remoteEnabled: true,
      requireConfirm: true,
    };
  },
};
globalThis.__TAURI_INTERNALS__ = mockInternals;
globalThis.window = {
  location: { search: "?remote=1" },
  isTauri: true,
  __TAURI_INTERNALS__: mockInternals,
};

const remoteApi = await import("../src/lib/remoteApi.ts");

function makeDeferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

// 1. get / set / subscribe / clear
{
  remoteApi.clearCachedRemoteState();
  assert.equal(remoteApi.getCachedRemoteState(), null);

  const seen = [];
  const unsub = remoteApi.subscribeRemoteState((s) => seen.push(s));

  const sample = remoteApi.normalizeRemoteState({
    deviceId: "dev-1",
    deviceName: "TestMac",
    platform: "macos",
    hubAllowed: true,
    bindStatus: "active",
    online: true,
    remoteEnabled: true,
    requireConfirm: true,
  });
  remoteApi.setCachedRemoteState(sample);
  assert.equal(remoteApi.getCachedRemoteState()?.deviceId, "dev-1");
  assert.equal(seen.length, 1);
  assert.equal(seen[0]?.deviceId, "dev-1");

  remoteApi.clearCachedRemoteState();
  assert.equal(remoteApi.getCachedRemoteState(), null);
  assert.equal(seen.length, 2);
  assert.equal(seen[1], null);

  unsub();
  remoteApi.setCachedRemoteState(sample);
  assert.equal(seen.length, 2);
}

// 2. Concurrent dedupe + 5s freshness window + force bypass
{
  remoteApi.clearCachedRemoteState();
  invokeCalls.length = 0;

  const d1 = makeDeferred();
  nextInvokeImpl = (cmd) => {
    assert.equal(cmd, "get_remote_state");
    return d1.promise;
  };

  const pA = remoteApi.refreshRemoteState({ force: false, silent: true });
  const pB = remoteApi.refreshRemoteState({ force: false, silent: true });
  assert.equal(invokeCalls.length, 1, "concurrent refreshes must coalesce to 1 IPC call");

  d1.resolve({
    deviceId: "dev-ipc-1",
    deviceName: "Mac1",
    platform: "macos",
    hubAllowed: true,
    bindStatus: "active",
    online: true,
    remoteEnabled: true,
    requireConfirm: true,
  });
  const [a, b] = await Promise.all([pA, pB]);
  assert.equal(a.deviceId, "dev-ipc-1");
  assert.equal(a, b);

  // Within 5s freshness window: zero extra IPC call, exact cached reference returned.
  const c = await remoteApi.refreshRemoteState({ force: false });
  assert.equal(invokeCalls.length, 1, "fresh cache must suppress extra IPC call within 5s");
  assert.equal(c, a);

  // force: true calls refresh_remote_access and updates cache.
  nextInvokeImpl = (cmd) => {
    assert.equal(cmd, "refresh_remote_access");
    return Promise.resolve({
      deviceId: "dev-ipc-1",
      deviceName: "Mac1-Refreshed",
      platform: "macos",
      hubAllowed: true,
      bindStatus: "active",
      online: true,
      remoteEnabled: true,
      requireConfirm: true,
    });
  };
  const d = await remoteApi.refreshRemoteState({ force: true });
  assert.equal(invokeCalls.length, 2);
  assert.equal(d.deviceName, "Mac1-Refreshed");
  assert.equal(remoteApi.getCachedRemoteState()?.deviceName, "Mac1-Refreshed");
}

// 3. setRemotePrefs broadcasts updated state immediately to all subscribers
{
  const events = [];
  const unsub = remoteApi.subscribeRemoteState((s) => events.push(s));
  nextInvokeImpl = (cmd, args) => {
    assert.equal(cmd, "set_remote_prefs");
    assert.equal(args.remoteEnabled, false);
    return Promise.resolve({
      deviceId: "dev-ipc-1",
      deviceName: "Mac1-Refreshed",
      platform: "macos",
      hubAllowed: true,
      bindStatus: "active",
      online: false,
      remoteEnabled: false,
      requireConfirm: true,
    });
  };
  const updated = await remoteApi.setRemotePrefs(false, true);
  assert.equal(updated.remoteEnabled, false);
  assert.equal(remoteApi.getCachedRemoteState()?.remoteEnabled, false);
  assert.equal(events.length, 1);
  assert.equal(events[0]?.remoteEnabled, false);
  unsub();
}

// 4. clearCachedRemoteState drops stale in-flight response (prevents account bleed)
{
  remoteApi.clearCachedRemoteState();
  invokeCalls.length = 0;

  const stale = makeDeferred();
  nextInvokeImpl = () => stale.promise;

  const pStale = remoteApi.refreshRemoteState({ force: true });
  remoteApi.clearCachedRemoteState();
  stale.resolve({
    deviceId: "dev-old-account",
    deviceName: "OldAccountMac",
    platform: "macos",
    hubAllowed: true,
    bindStatus: "active",
    online: true,
    remoteEnabled: true,
    requireConfirm: true,
  });
  await pStale;
  assert.equal(remoteApi.getCachedRemoteState(), null, "stale in-flight result must not repopulate cache after clear");
}

// A. In-flight non-force poll must not overwrite newer setRemotePrefs result
{
  remoteApi.clearCachedRemoteState();
  invokeCalls.length = 0;

  const poll = makeDeferred();
  nextInvokeImpl = (cmd) => {
    if (cmd === "get_remote_state") {
      return poll.promise;
    }
    assert.equal(cmd, "set_remote_prefs");
    return Promise.resolve({
      deviceId: "dev-ipc-1",
      deviceName: "Mac1-Prefs",
      platform: "macos",
      hubAllowed: true,
      bindStatus: "active",
      online: false,
      remoteEnabled: false,
      requireConfirm: true,
    });
  };

  const pPoll = remoteApi.refreshRemoteState({ force: false });
  const updated = await remoteApi.setRemotePrefs(false, true);
  assert.equal(updated.remoteEnabled, false);
  assert.equal(remoteApi.getCachedRemoteState()?.remoteEnabled, false);
  assert.equal(remoteApi.getCachedRemoteState()?.deviceName, "Mac1-Prefs");

  poll.resolve({
    deviceId: "dev-ipc-1",
    deviceName: "Mac1-StalePoll",
    platform: "macos",
    hubAllowed: true,
    bindStatus: "active",
    online: true,
    remoteEnabled: true,
    requireConfirm: true,
  });
  const pollResult = await pPoll;
  assert.equal(
    remoteApi.getCachedRemoteState()?.remoteEnabled,
    false,
    "late poll must not overwrite setRemotePrefs result",
  );
  assert.equal(remoteApi.getCachedRemoteState()?.deviceName, "Mac1-Prefs");
  assert.equal(
    pollResult.deviceName,
    "Mac1-Prefs",
    "superseded poll must resolve with the current cached state, not stale next",
  );
}

// B. In-flight non-force poll must not overwrite newer force refresh result
{
  remoteApi.clearCachedRemoteState();
  invokeCalls.length = 0;

  const poll = makeDeferred();
  const forced = makeDeferred();
  nextInvokeImpl = (cmd) => {
    if (cmd === "get_remote_state") {
      return poll.promise;
    }
    assert.equal(cmd, "refresh_remote_access");
    return forced.promise;
  };

  const pPoll = remoteApi.refreshRemoteState({ force: false });
  const pForce = remoteApi.refreshRemoteState({ force: true });
  assert.equal(invokeCalls.length, 2);

  forced.resolve({
    deviceId: "dev-ipc-1",
    deviceName: "Mac1-Forced",
    platform: "macos",
    hubAllowed: true,
    bindStatus: "active",
    online: true,
    remoteEnabled: true,
    requireConfirm: true,
  });
  const forcedState = await pForce;
  assert.equal(forcedState.deviceName, "Mac1-Forced");
  assert.equal(remoteApi.getCachedRemoteState()?.deviceName, "Mac1-Forced");

  poll.resolve({
    deviceId: "dev-ipc-1",
    deviceName: "Mac1-StalePoll",
    platform: "macos",
    hubAllowed: true,
    bindStatus: "active",
    online: false,
    remoteEnabled: false,
    requireConfirm: true,
  });
  const pollResult = await pPoll;
  assert.equal(
    remoteApi.getCachedRemoteState()?.deviceName,
    "Mac1-Forced",
    "late poll must not overwrite force refresh result",
  );
  assert.equal(remoteApi.getCachedRemoteState()?.remoteEnabled, true);
  assert.equal(
    pollResult.deviceName,
    "Mac1-Forced",
    "superseded poll must resolve with the current cached state, not stale next",
  );
}

// C. Freshness fast-path must reject as stale after clearCachedRemoteState (zero IPC),
//    and same-epoch newer writes must resolve to the newer cached snapshot.
{
  remoteApi.clearCachedRemoteState();
  invokeCalls.length = 0;

  nextInvokeImpl = (cmd) => {
    assert.equal(cmd, "get_remote_state");
    return Promise.resolve({
      deviceId: "dev-old-account",
      deviceName: "OldAccountMac",
      platform: "macos",
      hubAllowed: true,
      bindStatus: "active",
      online: true,
      remoteEnabled: true,
      requireConfirm: true,
    });
  };
  const oldState = await remoteApi.refreshRemoteState({ force: false });
  assert.equal(oldState.deviceId, "dev-old-account");
  assert.equal(remoteApi.getCachedRemoteState()?.deviceId, "dev-old-account");
  assert.equal(invokeCalls.length, 1);

  // Account switch/logout happens while the next call has already entered the 5s fast-path.
  const callsBeforeClear = invokeCalls.length;
  nextInvokeImpl = (cmd) => {
    throw new Error(`unexpected IPC after clear: ${cmd}`);
  };
  const pFast = remoteApi.refreshRemoteState({ force: false });
  remoteApi.clearCachedRemoteState();
  await assert.rejects(
    pFast,
    (err) => remoteApi.isRemoteStateStaleError(err),
    "fast-path promise must reject with RemoteStateStaleError after clear",
  );
  assert.equal(
    invokeCalls.length,
    callsBeforeClear,
    "fast-path after clear must not issue any IPC call",
  );
  assert.equal(
    remoteApi.getCachedRemoteState(),
    null,
    "cache must stay null after aborted fast-path",
  );

  // Same-epoch newer write: cache is updated to a newer snapshot after the fast-path
  // call was entered; the fast-path promise must resolve to the newer snapshot.
  remoteApi.setCachedRemoteState(
    remoteApi.normalizeRemoteState({
      deviceId: "dev-old-account",
      deviceName: "OldAccountMac",
      platform: "macos",
      hubAllowed: true,
      bindStatus: "active",
      online: true,
      remoteEnabled: true,
      requireConfirm: true,
    }),
  );
  const pFastNewer = remoteApi.refreshRemoteState({ force: false });
  const newerSnapshot = remoteApi.normalizeRemoteState({
    deviceId: "dev-newer-same-epoch",
    deviceName: "NewerSameEpochMac",
    platform: "macos",
    hubAllowed: true,
    bindStatus: "active",
    online: false,
    remoteEnabled: false,
    requireConfirm: true,
  });
  remoteApi.setCachedRemoteState(newerSnapshot);
  const fastNewerResult = await pFastNewer;
  assert.equal(
    fastNewerResult.deviceId,
    "dev-newer-same-epoch",
    "same-epoch fast-path must resolve to the newer cached snapshot",
  );
  assert.equal(fastNewerResult, newerSnapshot);
  assert.equal(remoteApi.getCachedRemoteState()?.deviceId, "dev-newer-same-epoch");
}

// D. Older authoritative mutator resolving after newer force refresh cannot clobber it
{
  remoteApi.clearCachedRemoteState();
  invokeCalls.length = 0;

  const olderPrefs = makeDeferred();
  const newerForce = makeDeferred();
  nextInvokeImpl = (cmd) => {
    if (cmd === "set_remote_prefs") return olderPrefs.promise;
    assert.equal(cmd, "refresh_remote_access");
    return newerForce.promise;
  };

  const pOlderPrefs = remoteApi.setRemotePrefs(false, true);
  const pNewerForce = remoteApi.refreshRemoteState({ force: true });

  newerForce.resolve({
    deviceId: "dev-ipc-1",
    deviceName: "NewerForce",
    platform: "macos",
    hubAllowed: true,
    bindStatus: "active",
    online: true,
    remoteEnabled: true,
    requireConfirm: true,
  });
  const forceResult = await pNewerForce;
  assert.equal(forceResult.deviceName, "NewerForce");

  olderPrefs.resolve({
    deviceId: "dev-ipc-1",
    deviceName: "OlderSetPrefs",
    platform: "macos",
    hubAllowed: true,
    bindStatus: "active",
    online: false,
    remoteEnabled: false,
    requireConfirm: true,
  });
  const olderResult = await pOlderPrefs;
  assert.equal(
    remoteApi.getCachedRemoteState()?.deviceName,
    "NewerForce",
    "older mutator must not clobber newer force refresh",
  );
  assert.equal(remoteApi.getCachedRemoteState()?.remoteEnabled, true);
  assert.equal(olderResult.deviceName, "NewerForce");
}

// E. Older getRemoteState resolving after newer setRemotePrefs cannot clobber it
{
  remoteApi.clearCachedRemoteState();
  invokeCalls.length = 0;

  const olderGet = makeDeferred();
  const newerPrefs = makeDeferred();
  nextInvokeImpl = (cmd) => {
    if (cmd === "get_remote_state") return olderGet.promise;
    assert.equal(cmd, "set_remote_prefs");
    return newerPrefs.promise;
  };

  const pOlderGet = remoteApi.getRemoteState();
  const pNewerPrefs = remoteApi.setRemotePrefs(true, false);

  newerPrefs.resolve({
    deviceId: "dev-ipc-1",
    deviceName: "NewerPrefs",
    platform: "macos",
    hubAllowed: true,
    bindStatus: "active",
    online: true,
    remoteEnabled: true,
    requireConfirm: false,
  });
  await pNewerPrefs;

  olderGet.resolve({
    deviceId: "dev-ipc-1",
    deviceName: "OlderGetRemoteState",
    platform: "macos",
    hubAllowed: true,
    bindStatus: "active",
    online: false,
    remoteEnabled: false,
    requireConfirm: true,
  });
  const olderGetResult = await pOlderGet;
  assert.equal(
    remoteApi.getCachedRemoteState()?.deviceName,
    "NewerPrefs",
    "older getRemoteState must not clobber newer setRemotePrefs",
  );
  assert.equal(remoteApi.getCachedRemoteState()?.remoteEnabled, true);
  assert.equal(olderGetResult.deviceName, "NewerPrefs");
}

// F. Non-force poll finishing while a write is in flight must not drop the write's result
{
  remoteApi.clearCachedRemoteState();
  invokeCalls.length = 0;

  const writeDeferred = makeDeferred();
  const pollDeferred = makeDeferred();
  nextInvokeImpl = (cmd) => {
    if (cmd === "set_remote_prefs") return writeDeferred.promise;
    assert.equal(cmd, "get_remote_state");
    return pollDeferred.promise;
  };

  const pWrite = remoteApi.setRemotePrefs(false, true);
  const pPoll = remoteApi.refreshRemoteState({ force: false });

  pollDeferred.resolve({
    deviceId: "dev-ipc-1",
    deviceName: "PollDuringWrite",
    platform: "macos",
    hubAllowed: true,
    bindStatus: "active",
    online: true,
    remoteEnabled: true,
    requireConfirm: true,
  });
  const pollResult = await pPoll;
  assert.equal(pollResult.deviceName, "PollDuringWrite");

  writeDeferred.resolve({
    deviceId: "dev-ipc-1",
    deviceName: "WriteFinal",
    platform: "macos",
    hubAllowed: true,
    bindStatus: "active",
    online: false,
    remoteEnabled: false,
    requireConfirm: true,
  });
  const writeResult = await pWrite;
  assert.equal(writeResult.deviceName, "WriteFinal");
  assert.equal(
    remoteApi.getCachedRemoteState()?.deviceName,
    "WriteFinal",
    "poll finishing first must not block the in-flight write from committing",
  );
  assert.equal(remoteApi.getCachedRemoteState()?.remoteEnabled, false);
}

globalThis.window = origWindow;
globalThis.isTauri = origIsTauri;
globalThis.__TAURI_INTERNALS__ = origInternals;
console.log("PASS test_remote_state_cache: all 10 scenarios verified");
