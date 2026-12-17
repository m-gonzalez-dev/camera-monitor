import es from "./locales/es.json" with { type: "json" };
import type { LiveStatus } from "./livePreview";

type CameraAction = "checking" | "capturing" | "remembering" | "forgetting";
type FixedStatus =
  | "chooseCamera" | "offline" | "missingCredentials" | "ready"
  | "reachable" | "photoCaptured" | "passwordSaved" | "passwordForgotten"
  | "connecting" | "stopped";

export type CameraStatus = LiveStatus
  | { kind: FixedStatus }
  | { kind: "action"; action: CameraAction }
  | { kind: "error"; detail: string };

export function cameraText(key: keyof typeof es, values: Record<string, string | number> = {}) {
  return es[key].replace(/\{(\w+)\}/g, (placeholder, name: string) => String(values[name] ?? placeholder));
}

export function cameraStatusText(status: CameraStatus) {
  switch (status.kind) {
    case "action":
      return cameraText(`camera.status.${status.action}`);
    case "error":
      return status.detail;
    case "live":
      return cameraText(`camera.status.live.${status.stream}`);
    case "reconnecting":
      return status.limit === null
        ? cameraText("camera.status.reconnectingOngoing", { attempt: status.attempt, detail: status.detail })
        : cameraText("camera.status.reconnecting", { attempt: status.attempt, limit: status.limit, detail: status.detail });
    default:
      return cameraText(`camera.status.${status.kind}`);
  }
}
