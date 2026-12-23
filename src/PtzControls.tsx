import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { MonitorIcon } from "./MonitorIcon";
import { cameraText, type Language } from "./cameraText";
import { diagnosticText } from "./diagnosticText";
import type { CameraAccess, PreviewSlot } from "./livePreview";

const directions = ["up", "left", "right", "down"] as const;

export function PtzControls({ slot, access, label, language }: {
  slot: PreviewSlot;
  access: CameraAccess;
  label: string;
  language: Language;
}) {
  const [id, setId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [moving, setMoving] = useState(false);
  const mounted = useRef(false);

  useEffect(() => {
    mounted.current = true;
    let disposed = false;
    let handle: string | null = null;

    function close(id: string) {
      void invoke("close_ptz", { id }).catch(() => undefined);
    }

    // Defer the probe until the effect is active, including during React's dev replay.
    void Promise.resolve().then(() => disposed ? undefined : invoke<string>("open_ptz", { slot, ...access })).then(
      (id) => {
        if (id === undefined) return;
        if (disposed) {
          close(id);
          return;
        }
        handle = id;
        setId(id);
        setError(null);
      },
      (error) => { if (!disposed) setError(String(error)); },
    );
    return () => {
      mounted.current = false;
      disposed = true;
      if (handle) close(handle);
    };
  }, [access, slot]);

  async function move(direction: typeof directions[number]) {
    if (!id || moving) return;
    setMoving(true);
    setError(null);
    try {
      await invoke("move_ptz", { id, direction });
    } catch (error) {
      if (mounted.current) setError(String(error));
    } finally {
      if (mounted.current) setMoving(false);
    }
  }

  const t = cameraText(language);
  const message = error ? diagnosticText(language, error)
    : moving ? t("ptz.moving")
    : id ? "" : t("ptz.checking");

  return (
    <div className="ptz-controls" id={`move-${slot}`} role="group" aria-label={t("camera.movePanel", { label })}>
      {id && <div className="ptz-directions">
        {directions.map((direction) => (
          <button key={direction} type="button" className="icon-button"
            aria-label={t(`ptz.move.${direction}`)} title={t(`ptz.${direction}`)} disabled={moving}
            onClick={() => void move(direction)}>
            <MonitorIcon name={direction} />
          </button>
        ))}
      </div>}
      <p role="status" className="ptz-status">{message}</p>
    </div>
  );
}
