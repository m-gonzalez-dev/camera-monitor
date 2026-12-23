use std::{
    io::Write,
    process::{Command, Stdio},
};

use serde::Serialize;
use uuid::Uuid;

const SCRIPT: &str = include_str!("keyring.py");

#[derive(Serialize)]
struct KeyringRequest<'a> {
    profile: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    password: Option<&'a str>,
}

fn keyring(mode: &str, profile: Uuid, password: Option<&str>) -> Result<Vec<u8>, String> {
    let mut child = Command::new("timeout")
        .args(["30s", "/usr/bin/python3", "-I", "-c", SCRIPT, mode])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("No se pudo iniciar el servicio local: {error}"))?;

    let request = KeyringRequest { profile, password };
    let sent = child.stdin.take().is_some_and(|mut pipe| {
        serde_json::to_writer(&mut pipe, &request).is_ok() && pipe.flush().is_ok()
    });
    if !sent {
        let _ = child.kill();
        let _ = child.wait();
        return Err("No se pudo enviar la solicitud al servicio local.".into());
    }
    let output = child
        .wait_with_output()
        .map_err(|_| "Se interrumpió el acceso al llavero.")?;
    if !output.status.success() {
        return Err(
            "No se pudo acceder al llavero. Verificá que esté desbloqueado e intentá de nuevo."
                .into(),
        );
    }
    Ok(output.stdout)
}

pub(crate) fn store_password(profile: Uuid, password: &str) -> Result<(), String> {
    keyring("store", profile, Some(password)).map(|_| ())
}

pub(crate) fn recall_password(profile: Uuid) -> Result<String, String> {
    let output = keyring("lookup", profile, None)?;
    serde_json::from_slice::<Option<String>>(&output)
        .map_err(|_| "No se pudo leer la respuesta del llavero.")?
        .ok_or_else(|| "El llavero no tiene esta contraseña. Ingresala de nuevo.".into())
}

pub(crate) fn forget_password(profile: Uuid) -> Result<(), String> {
    keyring("forget", profile, None).map(|_| ())
}
