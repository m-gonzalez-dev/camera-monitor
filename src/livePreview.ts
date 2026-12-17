import { invoke } from "@tauri-apps/api/core";

export type Jpeg = ArrayBuffer | number[];
export type CameraAccess = { address: string; password: string; rememberedId: string | null };
export type PreviewSlot = "primary" | "secondary";

type Stream = "sub" | "main";
type StartedPreview = { id: number; stream: Stream; canTryLegacy: boolean };
type LiveError = { message: string; retryable: boolean };
export type LiveStatus =
  | { kind: "tryingMain" }
  | { kind: "tryingLegacy" }
  | { kind: "reconnecting"; attempt: number; limit: number | null; detail: string }
  | { kind: "live"; stream: Stream };

type PreviewCallbacks = {
  onFrame: (frame: Jpeg) => void;
  onStatus: (status: LiveStatus) => void;
  onEnd: (error: LiveError) => void;
};

const frameIntervalMs = 66;
const retryDelaysMs = [750, 1_500, 3_000];
const slowRetryDelayMs = 15_000;
const stableStreamMs = 3_000;

function errorDetails(error: unknown): LiveError {
  if (typeof error === "object" && error !== null && "message" in error
    && typeof error.message === "string" && "retryable" in error) {
    return { message: error.message, retryable: error.retryable === true };
  }
  return { message: String(error), retryable: false };
}

export function openLivePreview(slot: PreviewSlot, access: CameraAccess, callbacks: PreviewCallbacks) {
  let stream: Stream = "sub";
  let stopped = false;
  let timer: number | undefined;
  let sessionId: number | null = null;
  let firstFrameAt: number | null = null;
  let hasPlayed = false;
  let retries = 0;
  let legacyOnly = false;
  let canTryLegacy = false;

  function stopSession(id: number) {
    return invoke("stop_live", { sessionId: id }).catch(() => undefined);
  }

  async function releaseSession() {
    const id = sessionId;
    sessionId = null;
    if (id !== null) await stopSession(id);
  }

  async function recover(error: unknown) {
    if (stopped) return;
    await releaseSession();
    if (stopped) return;

    const failure = errorDetails(error);
    if (canTryLegacy && firstFrameAt === null) {
      legacyOnly = true;
      callbacks.onStatus({ kind: "tryingLegacy" });
      void connect();
      return;
    }
    if (failure.retryable && stream === "sub" && firstFrameAt === null) {
      stream = "main";
      legacyOnly = false;
      callbacks.onStatus({ kind: "tryingMain" });
      void connect();
      return;
    }

    const fastDelay = retryDelaysMs[retries];
    if (!failure.retryable || (fastDelay === undefined && !hasPlayed)) {
      callbacks.onEnd(failure);
      return;
    }

    if (fastDelay === undefined) {
      // A longer outage may leave a different profile or endpoint available.
      stream = "sub";
      legacyOnly = false;
    }

    retries += 1;
    callbacks.onStatus({
      kind: "reconnecting",
      attempt: retries,
      limit: hasPlayed ? null : retryDelaysMs.length,
      detail: failure.message,
    });
    timer = window.setTimeout(connect, fastDelay ?? slowRetryDelayMs);
  }

  async function pollFrame(id: number) {
    try {
      const jpeg = await invoke<Jpeg>("read_live_frame", { sessionId: id });
      if (stopped) return;

      const size = Array.isArray(jpeg) ? jpeg.length : jpeg.byteLength;
      if (size > 0) {
        callbacks.onFrame(jpeg);
        const now = performance.now();
        if (firstFrameAt === null) {
          firstFrameAt = now;
          hasPlayed = true;
          callbacks.onStatus({ kind: "live", stream });
        } else if (now - firstFrameAt >= stableStreamMs) {
          retries = 0;
        }
      }

      timer = window.setTimeout(() => void pollFrame(id), frameIntervalMs);
    } catch (error) {
      await recover(error);
    }
  }

  async function connect() {
    if (stopped) return;
    firstFrameAt = null;
    canTryLegacy = false;
    try {
      const session = await invoke<StartedPreview>("start_live", { ...access, stream, slot, legacyOnly });
      if (stopped) {
        await stopSession(session.id);
        return;
      }

      stream = session.stream;
      canTryLegacy = session.canTryLegacy;
      sessionId = session.id;
      void pollFrame(session.id);
    } catch (error) {
      await recover(error);
    }
  }

  void connect();
  return () => {
    stopped = true;
    window.clearTimeout(timer);
    void releaseSession();
  };
}
