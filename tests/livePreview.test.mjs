import assert from "node:assert/strict";
import { test } from "node:test";
import { mockIPC } from "@tauri-apps/api/mocks";
import { openLivePreview } from "../src/livePreview.ts";

const frame = new Uint8Array([255, 216, 255, 217]).buffer;
const timeout = { message: "La cámara no entregó el primer fotograma.", retryable: true };
const flush = () => new Promise(setImmediate);

function preview(t, readFrame) {
  const previousWindow = globalThis.window;
  const timers = new Map();
  let nextTimer = 0;
  let nextSession = 0;
  const streams = [];
  const statuses = [];
  const errors = [];

  globalThis.window = {
    setTimeout(callback, delay) {
      const id = ++nextTimer;
      timers.set(id, { callback, delay });
      return id;
    },
    clearTimeout(id) {
      timers.delete(id);
    },
  };

  mockIPC((command, args) => {
    switch (command) {
      case "start_live":
        streams.push(args.stream);
        return { id: ++nextSession, stream: args.stream, canTryLegacy: false };
      case "read_live_frame":
        return readFrame();
      case "stop_live":
        return;
      default:
        assert.fail(`Unexpected command ${command}`);
    }
  });

  const stop = openLivePreview("primary", {
    address: "192.0.2.10", password: "test-only", rememberedId: null,
  }, {
    onFrame() {},
    onStatus: (status) => statuses.push(status),
    onEnd: (error) => errors.push(error),
  });

  t.after(async () => {
    stop();
    await flush();
    if (previousWindow === undefined) delete globalThis.window;
    else globalThis.window = previousWindow;
  });

  return {
    streams, statuses, errors, stop, timers,
    async advance(expectedDelay) {
      assert.equal(timers.size, 1);
      const [[id, { callback, delay }]] = timers;
      assert.equal(delay, expectedDelay);
      timers.delete(id);
      callback();
      await flush();
    },
  };
}

test("a previously live camera reconnects after the fast retries run out", async (t) => {
  let available = true;
  const session = preview(t, () => {
    if (!available) throw timeout;
    return frame;
  });
  await flush();
  assert.deepEqual(session.statuses.at(-1), { kind: "live", stream: "sub" });

  available = false;
  for (const delay of [66, 750, 1_500, 3_000, 15_000]) {
    await session.advance(delay);
  }
  assert.deepEqual(session.statuses.at(-1), {
    kind: "reconnecting", attempt: 5, limit: null, detail: timeout.message,
  });

  available = true;
  await session.advance(15_000);
  assert.equal(session.streams.at(-1), "sub");
  assert.deepEqual(session.statuses.at(-1), { kind: "live", stream: "sub" });
  assert.deepEqual(session.errors, []);

  available = false;
  await session.advance(66);
  session.stop();
  assert.equal(session.timers.size, 0);
});

test("the app reports a first-frame timeout after the initial retries", async (t) => {
  const session = preview(t, () => { throw timeout; });
  await flush();
  for (const delay of [750, 1_500, 3_000]) {
    await session.advance(delay);
  }
  assert.deepEqual(session.errors, [timeout]);
  assert.equal(session.timers.size, 0);
});

test("a permanent error stops retries after the stream has been live", async (t) => {
  const denied = { message: "La cámara rechazó la contraseña local (401).", retryable: false };
  let available = true;
  const session = preview(t, () => {
    if (!available) throw denied;
    return frame;
  });
  await flush();
  available = false;
  await session.advance(66);
  assert.deepEqual(session.errors, [denied]);
  assert.equal(session.timers.size, 0);
});
