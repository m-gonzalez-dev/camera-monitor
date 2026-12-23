import assert from "node:assert/strict";
import { test } from "node:test";
import { cameraStatusText, cameraText, preferredLanguage } from "../src/cameraText.ts";
import { diagnosticText } from "../src/diagnosticText.ts";

test("a saved language overrides the system language", () => {
  assert.equal(preferredLanguage("es", ["en-US"]), "es");
  assert.equal(preferredLanguage(null, ["fr-FR", "en-GB", "es-AR"]), "en");
  assert.equal(preferredLanguage("invalid", ["fr-FR"]), "es");
});

test("labels and live status can switch languages using the existing camera state", () => {
  const status = { kind: "live", stream: "sub" };
  assert.equal(cameraText("en")("camera.panel", { number: 2 }), "Camera 2");
  assert.equal(cameraText("es")("camera.panel", { number: 2 }), "Cámara 2");
  assert.equal(cameraStatusText("en", status), "Live · secondary stream");
  assert.equal(cameraStatusText("es", status), "En vivo · flujo secundario");
});

test("reconnection status translates the camera diagnostic and keeps retry counts", () => {
  const status = {
    kind: "reconnecting", attempt: 2, limit: 3,
    detail: "La cámara no entregó el primer fotograma.",
  };
  assert.equal(cameraStatusText("en", status), "Reconnecting (2/3)… The camera did not send the first frame.");
  assert.equal(cameraStatusText("es", status), "Reconectando (2/3)… La cámara no entregó el primer fotograma.");
});

test("diagnostics translate nested messages and preserve technical details", () => {
  assert.equal(
    diagnosticText("en", "No se pudo leer la transmisión: Tamaño de JPEG inválido"),
    "Could not read the stream: Invalid JPEG size",
  );
  assert.equal(
    diagnosticText("en", "No se pudo conectar a 192.0.2.10:554. Connection refused (os error 111)"),
    "Could not connect to 192.0.2.10:554. Connection refused (os error 111)",
  );
  assert.equal(
    diagnosticText("en", "GStreamer: exit status: 1. Recibió 0 bytes. GStreamer no pudo recibir el video."),
    "GStreamer: exit status: 1. Received 0 bytes. GStreamer could not receive video.",
  );
});
