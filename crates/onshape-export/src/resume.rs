use super::*;
#[derive(Serialize, Deserialize)]
pub(crate) struct Record {
    pub document: String,
    pub element: String,
    pub microversion: String,
    pub path: PathBuf,
    #[serde(default)]
    pub step_path: Option<PathBuf>,
}
fn default_host() -> String {
    "cad.onshape.com".into()
}
fn is_default_host(host: &String) -> bool {
    host == "cad.onshape.com"
}
#[derive(Serialize, Deserialize)]
pub(crate) struct HostedRecord {
    #[serde(default = "default_host", skip_serializing_if = "is_default_host")]
    pub host: String,
    #[serde(flatten)]
    pub record: Record,
}
impl std::ops::Deref for HostedRecord {
    type Target = Record;
    fn deref(&self) -> &Record {
        &self.record
    }
}
impl std::ops::DerefMut for HostedRecord {
    fn deref_mut(&mut self) -> &mut Record {
        &mut self.record
    }
}
pub(crate) fn load(p: Option<&Path>) -> Result<Vec<HostedRecord>, String> {
    match p {
        None => Ok(vec![]),
        Some(p) => match std::fs::read(p) {
            Ok(b) => serde_json::from_slice(&b)
                .map_err(|_| "The saved progress file cannot be read.".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
            Err(_) => Err("Could not read the saved progress file.".into()),
        },
    }
}
#[cfg(test)]
pub(crate) fn saved(s: &[HostedRecord], d: &str, e: &str, m: &str) -> bool {
    saved_host(s, "cad.onshape.com", d, e, m)
}
pub(crate) fn saved_host(s: &[HostedRecord], host: &str, d: &str, e: &str, m: &str) -> bool {
    s.iter().any(|r| {
        r.host == host
            && r.document == d
            && r.element == e
            && r.microversion == m
            && r.path.is_file()
    })
}
pub(crate) fn store<T: Serialize>(p: Option<&Path>, s: &[T]) -> Result<(), String> {
    if let Some(p) = p {
        atomic_write(p, &serde_json::to_vec_pretty(s).unwrap())
            .map_err(|_| "Could not save export progress.")?;
    }
    Ok(())
}

/// Local repair only: no transport or request is needed.
pub(crate) fn restore_step(record: &mut Record) -> Result<Option<PathBuf>, String> {
    let path = record
        .step_path
        .clone()
        .unwrap_or_else(|| record.path.with_extension("step"));
    if path.is_file() {
        record.step_path = Some(path);
        return Ok(None);
    }
    let bytes = std::fs::read(&record.path).map_err(|_| "Could not read the saved bundle.")?;
    if let Some(step) = bundle::stored_member(
        &bytes,
        &format!("partstudios/{}/export.step", record.element),
    )? {
        atomic_write(&path, step).map_err(|_| "Could not restore the STEP file.")?;
        record.step_path = Some(path.clone());
        Ok(Some(path))
    } else {
        Ok(None)
    }
}
