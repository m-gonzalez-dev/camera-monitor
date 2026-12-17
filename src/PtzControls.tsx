import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { MonitorIcon } from "./MonitorIcon";
import type { CameraAccess, PreviewSlot } from "./livePreview";

const directions = [
  { value: "up", label: "Arriba" },
  { value: "left", label: "Izquierda" },
  { value: "right", label: "Derecha" },
  { value: "down", label: "Abajo" },
] as const;

export function PtzControls({ slot, access, label }: { slot: PreviewSlot; access: CameraAccess; label: string }) {
  const [id, setId] = useState<string | null>(null);
  const [message, setMessage] = useState("Comprobando el movimiento por ONVIF…");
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
        setMessage("");
      },
      (error) => { if (!disposed) setMessage(String(error)); },
    );
    return () => {
      mounted.current = false;
      disposed = true;
      if (handle) close(handle);
    };
  }, [access, slot]);

  async function move(direction: typeof directions[number]["value"]) {
    if (!id || moving) return;
    setMoving(true);
    setMessage("Moviendo cámara…");
    try {
      await invoke("move_ptz", { id, direction });
      if (mounted.current) setMessage("");
    } catch (error) {
      if (mounted.current) setMessage(String(error));
    } finally {
      if (mounted.current) setMoving(false);
    }
  }

  return (
    <div className="ptz-controls" id={`move-${slot}`} role="group" aria-label={`Mover ${label.toLowerCase()}`}>
      {id && <div className="ptz-directions">
        {directions.map(({ value, label }) => (
          <button key={value} type="button" className="icon-button"
            aria-label={`Mover hacia ${label.toLowerCase()}`} title={label} disabled={moving}
            onClick={() => void move(value)}>
            <MonitorIcon name={value} />
          </button>
        ))}
      </div>}
      <p role="status" className="ptz-status">{message}</p>
    </div>
  );
}
