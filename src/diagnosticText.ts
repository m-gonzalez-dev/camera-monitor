import english from "./locales/en-diagnostics.json" with { type: "json" };
import type { Language } from "./cameraText.ts";

// Rust commands and camera-core return Spanish diagnostics. Translate their messages at the UI boundary.
const translations = new Map(Object.entries(english));
const templates = [...translations].filter(([source]) => source.includes("{")).map(([source, target]) => {
  const fields: string[] = [];
  const pattern = source.split(/(\{\w+\})/g).map((part) => {
    if (part.startsWith("{")) {
      fields.push(part.slice(1, -1));
      return "(.+?)";
    }
    return part.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  }).join("");
  return { pattern: new RegExp(`^${pattern}$`, "s"), fields, target };
});

export function diagnosticText(language: Language, message: string): string {
  if (language === "es") return message;
  const source = message.trim();
  const exact = translations.get(source);
  if (exact) return exact;

  for (const { pattern, fields, target } of templates) {
    const match = pattern.exec(source);
    if (!match) continue;
    return target.replace(/\{(\w+)\}/g, (placeholder, name: string) => {
      const index = fields.indexOf(name);
      return index === -1 ? placeholder : diagnosticText(language, match[index + 1]);
    });
  }
  return message;
}
