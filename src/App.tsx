import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { CameraPane } from "./CameraPane";
import { MonitorIcon } from "./MonitorIcon";
import "./App.css";
import type { CameraEntry } from "./useCameraPane";

type CameraDirectory = { cameras: CameraEntry[]; warning: string | null };
type Layout = "primary" | "secondary" | "split";

function App() {
  const [cameras, setCameras] = useState<CameraEntry[]>([]);
  const [layout, setLayout] = useState<Layout>("primary");
  const [searching, setSearching] = useState(true);
  const [warning, setWarning] = useState<string | null>(null);
  const [searchVersion, setSearchVersion] = useState(0);
  const lastSearch = useRef<{ version: number; revision: number; result: Promise<CameraDirectory> } | null>(null);
  const directoryRevision = useRef(0);

  useEffect(() => {
    if (lastSearch.current?.version !== searchVersion) {
      lastSearch.current = {
        version: searchVersion,
        revision: directoryRevision.current,
        result: invoke<CameraDirectory>("discover_cameras"),
      };
    }

    const request = lastSearch.current;
    let ignore = false;
    void request.result.then(
      (directory) => {
        if (ignore) return;
        if (request.revision === directoryRevision.current) setCameras(directory.cameras);
        setWarning(directory.warning);
        setSearching(false);
      },
      (error) => {
        if (ignore) return;
        setWarning(String(error));
        setSearching(false);
      },
    );
    return () => { ignore = true; };
  }, [searchVersion]);

  function searchCameras() {
    setSearching(true);
    setWarning(null);
    setSearchVersion((version) => version + 1);
  }

  function updateCameras(next: CameraEntry[]) {
    directoryRevision.current += 1;
    setCameras(next);
  }

  const online = cameras.filter((camera) => camera.online).length;
  const split = layout === "split";
  const searchStatus = searching ? "Buscando cámaras…"
    : online === 0 ? "Sin cámaras detectadas"
    : `${online} ${online === 1 ? "cámara detectada" : "cámaras detectadas"}`;

  return (
    <main className="monitor">
      <header className="monitor-toolbar">
        <h1>Monitor de cámaras</h1>
        <div className="monitor-actions">
          <span className="network-status" role="status">{searchStatus}</span>
          <button type="button" className="icon-button" aria-label="Buscar cámaras" title="Buscar cámaras"
            disabled={searching} onClick={searchCameras}>
            <MonitorIcon name="refresh" />
          </button>
          <div className="layout-switch" role="group" aria-label="Distribución de cámaras">
            <button type="button" className="icon-button" aria-label="Vista de una cámara" title="Una cámara"
              aria-pressed={!split} onClick={() => setLayout((current) => current === "split" ? "primary" : current)}>
              <MonitorIcon name="single" />
            </button>
            <button type="button" className="icon-button" aria-label="Vista de dos cámaras" title="Dos cámaras"
              aria-pressed={split} onClick={() => setLayout("split")}>
              <MonitorIcon name="split" />
            </button>
          </div>
        </div>
      </header>

      {warning && <p className="network-warning" role="status">{warning}</p>}
      <div className={split ? "monitor-grid is-split" : "monitor-grid"}>
        <CameraPane slot="primary" cameras={cameras} visible={layout !== "secondary"}
          onShowOnly={split ? () => setLayout("primary") : undefined} onCamerasChanged={updateCameras} />
        <CameraPane slot="secondary" cameras={cameras} visible={layout !== "primary"}
          onShowOnly={split ? () => setLayout("secondary") : undefined} onCamerasChanged={updateCameras} />
      </div>
    </main>
  );
}

export default App;
