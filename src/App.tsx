import { invoke, isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useRef, useState } from "react";
import { CameraPane } from "./CameraPane";
import { MonitorIcon } from "./MonitorIcon";
import { cameraText, preferredLanguage, type Language } from "./cameraText";
import { diagnosticText } from "./diagnosticText";
import "./App.css";
import type { CameraEntry } from "./useCameraPane";

type CameraDirectory = { cameras: CameraEntry[]; warning: string | null };
type Layout = "primary" | "secondary" | "split";

const languagePreference = "camera-monitor.language";

function initialLanguage() {
  try {
    return preferredLanguage(localStorage.getItem(languagePreference), navigator.languages);
  } catch {
    return preferredLanguage(null, navigator.languages);
  }
}

function App() {
  const [language, setLanguage] = useState(initialLanguage);
  const [cameras, setCameras] = useState<CameraEntry[]>([]);
  const [layout, setLayout] = useState<Layout>("primary");
  const [searching, setSearching] = useState(true);
  const [warning, setWarning] = useState<string | null>(null);
  const [searchVersion, setSearchVersion] = useState(0);
  const lastSearch = useRef<{ version: number; revision: number; result: Promise<CameraDirectory> } | null>(null);
  const directoryRevision = useRef(0);
  const t = cameraText(language);
  const title = t("app.title");

  useEffect(() => {
    document.documentElement.lang = language;
    document.title = title;
    if (isTauri()) void getCurrentWindow().setTitle(title).catch(console.error);
  }, [language, title]);

  function chooseLanguage(language: Language) {
    setLanguage(language);
    try {
      localStorage.setItem(languagePreference, language);
    } catch {
      // The selected language still applies when storage is unavailable.
    }
  }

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
  const searchStatus = searching ? t("app.searching")
    : online === 0 ? t("app.noCameras")
    : t(online === 1 ? "app.cameraDetected" : "app.camerasDetected", { count: online });

  return (
    <main className="monitor">
      <header className="monitor-toolbar">
        <h1>{title}</h1>
        <div className="monitor-actions">
          <span className="network-status" role="status">{searchStatus}</span>
          <button type="button" className="icon-button" aria-label={t("app.search")} title={t("app.search")}
            disabled={searching} onClick={searchCameras}>
            <MonitorIcon name="refresh" />
          </button>
          <div className="layout-switch" role="group" aria-label={t("app.cameraLayout")}>
            <button type="button" className="icon-button" aria-label={t("app.singleView")} title={t("app.singleViewTitle")}
              aria-pressed={!split} onClick={() => setLayout((current) => current === "split" ? "primary" : current)}>
              <MonitorIcon name="single" />
            </button>
            <button type="button" className="icon-button" aria-label={t("app.splitView")} title={t("app.splitViewTitle")}
              aria-pressed={split} onClick={() => setLayout("split")}>
              <MonitorIcon name="split" />
            </button>
          </div>
          <select className="language-select" aria-label={t("app.language")} title={t("app.language")}
            value={language} onChange={(event) => chooseLanguage(event.currentTarget.value === "en" ? "en" : "es")}>
            <option value="es" lang="es">Español</option>
            <option value="en" lang="en">English</option>
          </select>
        </div>
      </header>

      {warning && <p className="network-warning" role="status">{diagnosticText(language, warning)}</p>}
      <div className={split ? "monitor-grid is-split" : "monitor-grid"}>
        <CameraPane slot="primary" cameras={cameras} language={language} visible={layout !== "secondary"}
          onShowOnly={split ? () => setLayout("primary") : undefined} onCamerasChanged={updateCameras} />
        <CameraPane slot="secondary" cameras={cameras} language={language} visible={layout !== "primary"}
          onShowOnly={split ? () => setLayout("secondary") : undefined} onCamerasChanged={updateCameras} />
      </div>
    </main>
  );
}

export default App;
