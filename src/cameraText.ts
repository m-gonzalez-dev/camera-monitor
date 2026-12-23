import es from "./locales/es.json" with { type: "json" };
import en from "./locales/en.json" with { type: "json" };
import { diagnosticText } from "./diagnosticText.ts";
import type { LiveStatus } from "./livePreview";

export type Language = "es" | "en";
type MessageKey = keyof typeof es;
const messages: Record<Language, Record<MessageKey, string>> = { es, en };

export function preferredLanguage(stored: string | null, locales: readonly string[]): Language {
  if (stored === "es" || stored === "en") return stored;
  for (const locale of locales) {
    const language = locale.toLowerCase().split("-")[0];
    if (language === "es" || language === "en") return language;
  }
  return "es";
}

type CameraAction = "checking" | "capturing" | "remembering" | "forgetting";
type FixedStatus =
  | "chooseCamera" | "offline" | "missingCredentials" | "ready"
  | "reachable" | "photoCaptured" | "passwordSaved" | "passwordForgotten"
  | "connecting" | "stopped";

export type CameraStatus = LiveStatus
  | { kind: FixedStatus }
  | { kind: "action"; action: CameraAction }
  | { kind: "error"; detail: string };

export function cameraText(language: Language) {
  return (key: MessageKey, values: Record<string, string | number> = {}) => (
    messages[language][key].replace(/\{(\w+)\}/g, (placeholder, name: string) => String(values[name] ?? placeholder))
  );
}

export function cameraStatusText(language: Language, status: CameraStatus) {
  const t = cameraText(language);
  switch (status.kind) {
    case "action":
      return t(`camera.status.${status.action}`);
    case "error":
      return diagnosticText(language, status.detail);
    case "live":
      return t(`camera.status.live.${status.stream}`);
    case "reconnecting": {
      const detail = diagnosticText(language, status.detail);
      return status.limit === null
        ? t("camera.status.reconnectingOngoing", { attempt: status.attempt, detail })
        : t("camera.status.reconnecting", { attempt: status.attempt, limit: status.limit, detail });
    }
    default:
      return t(`camera.status.${status.kind}`);
  }
}
