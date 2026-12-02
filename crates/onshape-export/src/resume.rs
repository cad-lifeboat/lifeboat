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
#[derive(Default)]
pub(crate) struct State {
    records: Vec<HostedRecord>,
    sizes: std::collections::HashMap<PathBuf, u64>,
}
impl std::ops::Deref for State {
    type Target = Vec<HostedRecord>;
    fn deref(&self) -> &Self::Target {
        &self.records
    }
}
impl std::ops::DerefMut for State {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.records
    }
}
impl Serialize for State {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        #[derive(Serialize)]
        struct Row<'a> {
            #[serde(flatten)]
            record: &'a HostedRecord,
            #[serde(skip_serializing_if = "Option::is_none")]
            file_size: Option<&'a u64>,
        }
        let mut seq = serializer.serialize_seq(Some(self.records.len()))?;
        for record in &self.records {
            seq.serialize_element(&Row {
                record,
                file_size: self.sizes.get(&record.path),
            })?;
        }
        seq.end()
    }
}

impl State {
    pub(crate) fn push(&mut self, record: HostedRecord) {
        if let Ok(meta) = std::fs::metadata(&record.path) {
            self.sizes.insert(record.path.clone(), meta.len());
        }
        self.records.push(record);
    }
    pub(crate) fn push_written(&mut self, record: HostedRecord, size: u64) {
        self.sizes.insert(record.path.clone(), size);
        self.records.push(record);
    }
}
pub(crate) fn load(p: Option<&Path>) -> Result<State, String> {
    match p {
        None => Ok(State::default()),
        Some(p) => match std::fs::read(p) {
            Ok(b) => {
                // Keep complete rows even when the last write was interrupted.
                let rows = serde_json::from_slice::<Vec<Value>>(&b).unwrap_or_else(|_| {
                    let mut rows = Vec::new();
                    let mut rest = b.as_slice();
                    if rest.first() != Some(&b'[') {
                        return rows;
                    }
                    rest = &rest[1..];
                    loop {
                        let mut stream =
                            serde_json::Deserializer::from_slice(rest).into_iter::<Value>();
                        let Some(Ok(row)) = stream.next() else { break };
                        rows.push(row);
                        rest = &rest[stream.byte_offset()..];
                        rest = rest.trim_ascii_start();
                        if rest.first() != Some(&b',') {
                            break;
                        }
                        rest = &rest[1..];
                    }
                    rows
                });
                let mut state = State::default();
                for row in rows {
                    let Ok(record) = serde_json::from_value::<HostedRecord>(row.clone()) else {
                        continue;
                    };
                    let Ok(meta) = std::fs::metadata(&record.path) else {
                        continue;
                    };
                    let size = row
                        .get("file_size")
                        .and_then(Value::as_u64)
                        .unwrap_or(meta.len());
                    if meta.len() != size || !valid_file(&record.path, Some(size)) {
                        continue;
                    }
                    state.push_written(record, size);
                }
                Ok(state)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
            Err(_) => Err("Could not read the saved progress file.".into()),
        },
    }
}
// Historical callers can still use plain records; loaded progress also carries sizes.
pub(crate) trait SavedRecords {
    fn records(&self) -> &[HostedRecord];
    fn size(&self, _path: &Path) -> Option<u64> {
        None
    }
}
impl SavedRecords for State {
    fn records(&self) -> &[HostedRecord] {
        &self.records
    }
    fn size(&self, path: &Path) -> Option<u64> {
        self.sizes.get(path).copied()
    }
}
impl SavedRecords for [HostedRecord] {
    fn records(&self) -> &[HostedRecord] {
        self
    }
}
impl<const N: usize> SavedRecords for [HostedRecord; N] {
    fn records(&self) -> &[HostedRecord] {
        self
    }
}
impl SavedRecords for Vec<HostedRecord> {
    fn records(&self) -> &[HostedRecord] {
        self
    }
}
#[cfg(test)]
pub(crate) fn saved<S: SavedRecords + ?Sized>(s: &S, d: &str, e: &str, m: &str) -> bool {
    saved_host(s, "cad.onshape.com", d, e, m)
}
pub(crate) fn saved_host<S: SavedRecords + ?Sized>(
    s: &S,
    host: &str,
    d: &str,
    e: &str,
    m: &str,
) -> bool {
    s.records().iter().any(|r| {
        r.host == host
            && r.document == d
            && r.element == e
            && r.microversion == m
            && valid_file(&r.path, s.size(&r.path))
    })
}
pub(crate) fn store<T: Serialize + ?Sized>(p: Option<&Path>, s: &T) -> Result<(), String> {
    if let Some(p) = p {
        atomic_write(
            p,
            &serde_json::to_vec_pretty(s).map_err(|_| "Could not save export progress.")?,
        )
        .map_err(|_| "Could not save export progress.")?;
    }
    Ok(())
}

/// Local repair only: no transport or request is needed.
pub(crate) fn restore_step(record: &mut Record) -> Result<Option<PathBuf>, String> {
    if record.path.extension().and_then(|s| s.to_str()) == Some("step") {
        return Ok(None);
    }
    let path = record
        .step_path
        .clone()
        .unwrap_or_else(|| record.path.with_extension("step"));
    // Trusted when present: comparing it with the bundle would read every file on each resume.
    if std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() > 0) {
        record.step_path = Some(path);
        return Ok(None);
    }
    if let Some(step) = bundle::read_member(
        &record.path,
        &format!("partstudios/{}/export.step", record.element),
    )? {
        atomic_write(&path, &step).map_err(|_| "Could not restore the STEP file.")?;
        record.step_path = Some(path.clone());
        Ok(Some(path))
    } else {
        Ok(None)
    }
}

fn valid_file(path: &Path, size: Option<u64>) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    size.is_none_or(|size| meta.len() == size)
        && meta.is_file()
        && meta.len() > 0
        && (path.extension().and_then(|s| s.to_str()) != Some("onshape-bundle")
            || bundle::valid_tail(path))
}

pub(crate) fn recover(dir: &Path, state: &mut State) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("onshape-bundle")
            || !valid_file(&path, None)
        {
            continue;
        }
        if state.iter().any(|r| r.path == path) {
            continue;
        }
        let Ok(Some(manifest)) = bundle::read_member(&path, "manifest.json") else {
            continue;
        };
        let Ok(m) = serde_json::from_slice::<Value>(&manifest) else {
            continue;
        };
        let (Some(document), Some(element), Some(mid)) = (
            m["document"]["id"].as_str(),
            m["root_element"].as_str(),
            m["document"]["microversion"].as_str(),
        ) else {
            continue;
        };
        let host = m["document"]["host"].as_str().unwrap_or("cad.onshape.com");
        if !saved_host(state, host, document, element, mid) {
            state.push(HostedRecord {
                host: host.into(),
                record: Record {
                    document: document.into(),
                    element: element.into(),
                    microversion: mid.into(),
                    path,
                    step_path: None,
                },
            });
        }
    }
}
