import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import type { CameraStatus } from "./cameraText";
import { openLivePreview, type CameraAccess, type Jpeg, type PreviewSlot } from "./livePreview";

export type CameraEntry = {
  address: string;
  name: string | null;
  protocols: string[];
  rememberedId: string | null;
  online: boolean;
  canRemember: boolean;
};

type RememberedCamera = { id: string; cameras: CameraEntry[] };

export function cameraKey(camera: CameraEntry) {
  return camera.rememberedId ?? camera.address;
}

function imageUrl(jpeg: Jpeg) {
  const bytes = jpeg instanceof ArrayBuffer ? jpeg : new Uint8Array(jpeg);
  return bytes.byteLength > 0
    ? URL.createObjectURL(new Blob([bytes], { type: "image/jpeg" }))
    : null;
}

export function useCameraPane(
  slot: PreviewSlot,
  cameras: CameraEntry[],
  visible: boolean,
  onCamerasChanged: (cameras: CameraEntry[]) => void,
) {
  const [selection, setSelection] = useState("");
  const [manualAddress, setManualAddress] = useState("");
  const [password, setPassword] = useState("");
  const [notice, setNotice] = useState<CameraStatus | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [photoUrl, setPhotoUrl] = useState<string | null>(null);
  const [liveAccess, setLiveAccess] = useState<CameraAccess | null>(null);
  const [ptzAccess, setPtzAccess] = useState<CameraAccess | null>(null);
  const mounted = useRef(false);

  const selected = cameras.find((camera) => cameraKey(camera) === selection);
  const manual = selection === "manual";
  const address = selected?.address ?? (manual ? manualAddress : "");
  const savedId = selected?.rememberedId ?? null;
  const rememberedId = selected?.online ? savedId : null;
  const access: CameraAccess = { address, password, rememberedId };
  const watching = liveAccess !== null;
  const actionPending = notice?.kind === "action";
  const busy = watching || actionPending;
  const canReachCamera = Boolean(address.trim()) && selected?.online !== false;
  const canOpenCamera = canReachCamera && Boolean(password.length || rememberedId);

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  useEffect(() => {
    if (!photoUrl) return;
    return () => URL.revokeObjectURL(photoUrl);
  }, [photoUrl]);

  useEffect(() => {
    if (!visible) setPtzAccess(null);
  }, [visible]);

  useEffect(() => {
    if (!liveAccess) return;
    if (!visible) {
      setLiveAccess(null);
      setNotice({ kind: "stopped" });
      return;
    }

    return openLivePreview(slot, liveAccess, {
      onFrame: (jpeg) => setPhotoUrl(imageUrl(jpeg)),
      onStatus: setNotice,
      onEnd: (error) => {
        setLiveAccess(null);
        setNotice({ kind: "error", detail: error.message });
      },
    });
  }, [liveAccess, slot, visible]);

  function chooseCamera(key: string) {
    const camera = cameras.find((entry) => cameraKey(entry) === key);
    setSelection(key);
    changeAddress("");
    setPhotoUrl(null);
    setNotice(null);
    setSettingsOpen(key === "manual" || Boolean(camera?.online && !camera.rememberedId));
  }

  function changeAddress(value: string) {
    setManualAddress(value);
    changePassword("");
  }

  function changePassword(value: string) {
    setPassword(value);
    setPtzAccess(null);
  }

  function toggleSettings() {
    setSettingsOpen((open) => !open);
  }

  function togglePtz() {
    setPtzAccess((current) => current ? null : liveAccess ?? access);
  }

  function showError(error: unknown) {
    setNotice({ kind: "error", detail: String(error) });
  }

  async function checkCameraConnection() {
    setNotice({ kind: "action", action: "checking" });
    try {
      await invoke("check_camera_connection", access);
      setNotice({ kind: "reachable" });
    } catch (error) {
      showError(error);
    }
  }

  async function capturePhoto() {
    setNotice({ kind: "action", action: "capturing" });
    try {
      const jpeg = await invoke<Jpeg>("capture_frame", access);
      if (!mounted.current) return;
      setPhotoUrl(imageUrl(jpeg));
      setNotice({ kind: "photoCaptured" });
    } catch (error) {
      showError(error);
    }
  }

  function startLive() {
    setNotice({ kind: "connecting" });
    setPhotoUrl(null);
    setSettingsOpen(false);
    setLiveAccess(access);
  }

  function stopLive() {
    setLiveAccess(null);
    setNotice({ kind: "stopped" });
  }

  async function rememberPassword() {
    setNotice({ kind: "action", action: "remembering" });
    try {
      const result = await invoke<RememberedCamera>("remember_camera", { address, password });
      onCamerasChanged(result.cameras);
      setSelection(result.id);
      changePassword("");
      setNotice({ kind: "passwordSaved" });
    } catch (error) {
      showError(error);
    }
  }

  async function forgetPassword(id: string) {
    setNotice({ kind: "action", action: "forgetting" });
    try {
      const next = await invoke<CameraEntry[]>("forget_camera", { id });
      const available = next.find((camera) => camera.online && camera.address === address);
      onCamerasChanged(next);
      setSelection(available ? cameraKey(available) : "");
      changePassword("");
      setNotice({ kind: "passwordForgotten" });
    } catch (error) {
      showError(error);
    }
  }

  const status: CameraStatus = notice ?? (
    !selection ? { kind: "chooseCamera" }
      : selected?.online === false ? { kind: "offline" }
      : !canOpenCamera ? { kind: "missingCredentials" }
      : { kind: "ready" }
  );

  return {
    selection, selected, manual, manualAddress, password, savedId, rememberedId,
    photoUrl, status, settingsOpen, ptzAccess, watching, busy, canReachCamera, canOpenCamera,
    canTogglePtz: Boolean(ptzAccess) || (!actionPending && (canOpenCamera || watching)),
    chooseCamera, changeAddress, changePassword, toggleSettings, togglePtz,
    checkCameraConnection, capturePhoto, startLive, stopLive, rememberPassword, forgetPassword,
  };
}
