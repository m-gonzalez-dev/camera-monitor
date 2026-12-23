import { cameraStatusText, cameraText, type Language } from "./cameraText";
import type { PreviewSlot } from "./livePreview";
import { MonitorIcon } from "./MonitorIcon";
import { PtzControls } from "./PtzControls";
import { cameraKey, useCameraPane, type CameraEntry } from "./useCameraPane";

function cameraName(camera: CameraEntry, index: number, t: ReturnType<typeof cameraText>) {
  const name = camera.name && camera.name !== camera.address
    ? camera.name
    : t("camera.device", { number: index + 1 });
  return camera.online ? name : t("camera.offlineOption", { name });
}

export function CameraPane({ slot, cameras, language, visible, onShowOnly, onCamerasChanged }: {
  slot: PreviewSlot;
  cameras: CameraEntry[];
  language: Language;
  visible: boolean;
  onShowOnly?: () => void;
  onCamerasChanged: (cameras: CameraEntry[]) => void;
}) {
  const {
    selection, selected, manual, manualAddress, password, savedId, rememberedId,
    photoUrl, status, settingsOpen, ptzAccess, watching, busy, canReachCamera, canOpenCamera, canTogglePtz,
    chooseCamera, changeAddress, changePassword, toggleSettings, togglePtz,
    checkCameraConnection, capturePhoto, startLive, stopLive, rememberPassword, forgetPassword,
  } = useCameraPane(slot, cameras, visible, onCamerasChanged);

  const t = cameraText(language);
  const label = t("camera.panel", { number: slot === "primary" ? 1 : 2 });
  const panel = { label: label.toLowerCase() };

  return (
    <section className="camera-pane" aria-label={label} hidden={!visible}>
      <div className="pane-toolbar">
        <label className="camera-selector">
          <span>{label}</span>
          <select
            aria-label={t("camera.selectPanel", panel)}
            value={manual || selected ? selection : ""}
            disabled={busy}
            onChange={(event) => chooseCamera(event.currentTarget.value)}
          >
            <option value="">{t("camera.select")}</option>
            {cameras.map((camera, index) => (
              <option key={cameraKey(camera)} value={cameraKey(camera)}>
                {cameraName(camera, index, t)}
              </option>
            ))}
            <option value="manual">{t("camera.manual")}</option>
          </select>
        </label>

        <div className="pane-actions" role="group" aria-label={t("camera.controls", panel)}>
          {watching ? (
            <button type="button" className="icon-button transport" aria-label={t("camera.stopPanel", panel)} title={t("camera.stop")}
              onClick={stopLive}>
              <MonitorIcon name="stop" />
            </button>
          ) : (
            <button type="button" className="icon-button transport" aria-label={t("camera.playPanel", panel)} title={t("camera.play")}
              disabled={busy || !canOpenCamera} onClick={startLive}>
              <MonitorIcon name="play" />
            </button>
          )}
          <button type="button" className="icon-button" aria-label={t("camera.capturePanel", panel)} title={t("camera.capture")}
            disabled={busy || !canOpenCamera} onClick={capturePhoto}>
            <MonitorIcon name="photo" />
          </button>
          <button type="button" className="icon-button" aria-label={t("camera.movePanel", panel)} title={t("camera.move")}
            disabled={!canTogglePtz}
            aria-expanded={Boolean(ptzAccess)} aria-controls={`move-${slot}`}
            onClick={togglePtz}>
            <MonitorIcon name="move" />
          </button>
          <button type="button" className="icon-button" aria-label={t("camera.settingsPanel", panel)} title={t("camera.settings")}
            disabled={!selected && !manual} aria-expanded={settingsOpen} aria-controls={`settings-${slot}`}
            onClick={toggleSettings}>
            <MonitorIcon name="settings" />
          </button>
          {onShowOnly && (
            <button type="button" className="icon-button" aria-label={t("camera.showOnlyPanel", panel)} title={t("camera.showOnly")}
              onClick={onShowOnly}>
              <MonitorIcon name="expand" />
            </button>
          )}
        </div>
      </div>

      <div className="camera-viewport">
        {photoUrl ? <img src={photoUrl} alt={t("camera.image", panel)} /> : (
          <div className="camera-placeholder" aria-hidden="true">
            <MonitorIcon name="video" />
            <span>{t(selection ? "camera.noImage" : "camera.unassigned")}</span>
          </div>
        )}
      </div>
      <p role="status" className={status.kind === "live" ? "pane-status is-live" : "pane-status"}>
        {cameraStatusText(language, status)}
      </p>
      {visible && ptzAccess && <PtzControls slot={slot} access={ptzAccess} label={panel.label} language={language} />}

      <form id={`settings-${slot}`} className="pane-settings" hidden={!settingsOpen || (!selected && !manual)}
        onSubmit={(event) => {
          event.preventDefault();
          if (!busy && canReachCamera) void checkCameraConnection();
        }}>
        <div className="settings-fields">
          {manual && (
            <label>{t("camera.address")}
              <input value={manualAddress} autoComplete="off" disabled={busy} placeholder="192.168.1.50"
                onChange={(event) => changeAddress(event.currentTarget.value)} />
            </label>
          )}
          <label>{t("camera.password")}
            <input type="password" value={password} autoComplete="off" disabled={busy || selected?.online === false}
              placeholder={t(rememberedId ? "camera.passwordSaved" : "camera.passwordPrompt")}
              onChange={(event) => changePassword(event.currentTarget.value)} />
          </label>
        </div>
        <div className="settings-actions">
          <button type="submit" disabled={busy || !canReachCamera}>{t("camera.testConnection")}</button>
          {selected?.canRemember && (
            <button type="button" onClick={rememberPassword} disabled={busy || !password}>
              {t(rememberedId ? "camera.updatePassword" : "camera.rememberPassword")}
            </button>
          )}
          {savedId && (
            <button type="button" disabled={busy} onClick={() => void forgetPassword(savedId)}>
              {t("camera.forgetPassword")}
            </button>
          )}
        </div>
      </form>
    </section>
  );
}
