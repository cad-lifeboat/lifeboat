use super::*;
fn needs_topology(v: &Value) -> bool {
    match v {
        Value::Array(a) => a.iter().any(needs_topology),
        Value::Object(m) => {
            let t = m.get("btType").and_then(Value::as_str).unwrap_or("");
            (t.contains("Query") && !t.contains("Parameter") && !t.contains("Sketch"))
                || m.values().any(needs_topology)
        }
        _ => false,
    }
}

pub(crate) fn safe_name(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_.".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut s = s.trim().trim_matches(['.', ' ']).to_owned();
    s = s.chars().take(80).collect();
    s = s.trim_end_matches(['.', ' ']).to_owned();
    let base = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    if matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (base.len() == 4
            && (base.starts_with("COM") || base.starts_with("LPT"))
            && matches!(base.as_bytes()[3], b'1'..=b'9'))
    {
        s.insert(0, '_');
    }
    let s: String = s.chars().take(80).collect();
    let s = s.trim_end_matches(['.', ' ']);
    if s.is_empty() {
        "onshape".into()
    } else {
        s.to_owned()
    }
}

pub(crate) fn save(
    f: &mut Fetcher<'_>,
    link: &Link,
    mid: &str,
    name: &str,
    tab_row: &Value,
    opts: &Options,
) -> Result<(PathBuf, Option<PathBuf>, bool, u64), String> {
    let did = &link.document_id;
    let wid = &link.workspace_or_version_id;
    let kind = &link.kind;
    let eid = tab_row["id"]
        .as_str()
        .ok_or("Onshape did not provide a Part Studio identifier.")?;
    let base = format!("/partstudios/d/{did}/m/{mid}/e/{eid}");
    let prefix = format!("partstudios/{eid}");
    let mut files: Vec<(String, Vec<u8>, &str)> = Vec::new();
    let mut paths = serde_json::Map::new();

    let features_text = f.text(
        "GET",
        &format!("{base}/features"),
        "rollbackBarIndex=-1&includeGeometryIds=true&noSketchGeometry=false",
        None,
    )?;
    let list = serde_json::from_str::<Value>(&features_text)
        .ok()
        .and_then(|v| v["features"].as_array().cloned())
        .ok_or("Onshape sent a feature list this app cannot read.")?;
    files.push((
        format!("{prefix}/features.json"),
        features_text.into_bytes(),
        "m",
    ));
    paths.insert("features".into(), json!(format!("{prefix}/features.json")));

    let mut wanted = std::collections::BTreeSet::new();
    for (i, feat) in list.iter().enumerate() {
        let on = feat["suppressed"] != true;
        if on && needs_topology(feat) {
            wanted.insert(i);
        }
        let ftype = feat["featureType"].as_str().unwrap_or("");
        let is_new = feat["parameters"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|p| p["parameterId"] == "operationType" && p["value"] == "NEW");
        if on
            && (matches!(ftype, "derived" | "importDerived")
                || (matches!(ftype, "extrude" | "revolve") && is_new))
        {
            wanted.insert(i);
            wanted.insert(i + 1);
        }
    }
    for &i in &wanted {
        let bar = if i >= list.len() {
            "-1".to_owned()
        } else {
            i.to_string()
        };
        let t = f.text(
            "GET",
            &format!("{base}/bodydetails"),
            &format!("rollbackBarIndex={bar}&includeGeometricData=true"),
            None,
        )?;
        files.push((
            format!("{prefix}/bodydetails/{i}.json"),
            t.into_bytes(),
            "m",
        ));
    }
    let indices: Vec<usize> = wanted.into_iter().collect();
    files.push((
        format!("{prefix}/bodydetails/index.json"),
        serde_json::to_vec(&indices).unwrap(),
        "m",
    ));
    paths.insert(
        "bodydetails".into(),
        json!(format!("{prefix}/bodydetails/index.json")),
    );

    if let Some(t) = f.call(
        "GET",
        &format!("/elements/d/{did}/m/{mid}/e/{eid}/configuration"),
        "",
        None,
        true,
        false,
    )? {
        files.push((format!("{prefix}/configuration.json"), t.into_bytes(), "m"));
        paths.insert(
            "configuration".into(),
            json!(format!("{prefix}/configuration.json")),
        );
    }
    if let Some(t) = f.call(
        "GET",
        &format!("/variables/d/{did}/{kind}/{wid}/e/{eid}/variables"),
        "includeValuesAndReferencedVariables=true",
        None,
        true,
        false,
    )? {
        files.push((format!("{prefix}/variables.json"), t.into_bytes(), "w"));
        paths.insert(
            "variables".into(),
            json!(format!("{prefix}/variables.json")),
        );
    }
    let sketch_only = !list.is_empty()
        && list.iter().all(|x| {
            x["suppressed"] == true
                || x["parentSuppressed"] == true
                || matches!(
                    x["featureType"].as_str(),
                    Some("newSketch" | "assignVariable")
                )
        });
    if !sketch_only {
        let mut job = f.json("POST", &format!("/partstudios/d/{did}/{kind}/{wid}/e/{eid}/export/step"), "", Some(json!({
            "storeInDocument": false, "notifyUser": false, "triggerAutoDownload": false, "grouping": true,
            "isYAxisUp": false, "excludeHiddenEntities": false, "stepVersionString": "AP242", "stepUnit": "METER"})))?;
        let mut polls = 0;
        while job["requestState"] == "ACTIVE" && polls < 20 {
            polls += 1;
            let id = job["id"].as_str().unwrap_or("").to_owned();
            job = f.json("GET", &format!("/translations/{id}"), "", None)?;
        }
        let ids = job["resultExternalDataIds"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if job["requestState"] != "DONE" || ids.len() != 1 {
            return Err("Onshape could not export the shape to STEP. Check that the Part Studio has no errors, then try again.".into());
        }
        let step = f
            .call(
                "GET",
                &format!(
                    "/documents/d/{did}/externaldata/{}",
                    ids[0].as_str().unwrap_or("")
                ),
                "",
                None,
                false,
                true,
            )?
            .unwrap_or_default();
        files.push((format!("{prefix}/export.step"), step.into_bytes(), "w"));
        paths.insert("step".into(), json!(format!("{prefix}/export.step")));
    }
    let sketches = f.text("GET", &format!("{base}/sketches"), "", None)?;
    files.push((
        format!("{prefix}/sketches.json"),
        sketches.into_bytes(),
        "m",
    ));
    paths.insert("sketches".into(), json!(format!("{prefix}/sketches.json")));

    let fids: Vec<String> = list
        .iter()
        .filter_map(|x| x["featureId"].as_str())
        .map(|s| json!(s).to_string())
        .collect();
    let script = format!(
        r#"function(context is Context, queries is map) {{
  var out = {{"bodies": [], "created": {{}}}};
  for (var b in evaluateQuery(context, qAllModifiableSolidBodies())) {{
    var faces = [];
    for (var f in evaluateQuery(context, qOwnedByBody(b, EntityType.FACE)))
      faces = append(faces, {{"id": transientQueriesToStrings(f), "s": toString(try silent(evSurfaceDefinition(context, {{"face": f}})))}});
    var edges = [];
    for (var e in evaluateQuery(context, qOwnedByBody(b, EntityType.EDGE)))
      edges = append(edges, {{"id": transientQueriesToStrings(e), "c": toString(try silent(evCurveDefinition(context, {{"edge": e}}))),
                             "ends": toString(try silent(evEdgeTangentLines(context, {{"edge": e, "parameters": [0, 1]}})))}});
    out.bodies = append(out.bodies, {{"id": transientQueriesToStrings(b), "faces": faces, "edges": edges}});
  }}
  for (var fid in [{}]) out.created[fid] = transientQueriesToStrings(evaluateQuery(context, qCreatedBy(makeId(fid))));
  return out;
}}"#,
        fids.join(", ")
    );
    let fs = f.text(
        "POST",
        &format!("{base}/featurescript"),
        "",
        Some(json!({"script": script, "queries": {}})),
    )?;
    files.push((
        format!("{prefix}/featurescript-final.json"),
        fs.into_bytes(),
        "m",
    ));

    let final_mid = f.json(
        "GET",
        &format!("/documents/d/{did}/{kind}/{wid}/currentmicroversion"),
        "",
        None,
    )?["microversion"]
        .clone();
    if final_mid != mid {
        return Err("The document changed while it was being exported. Click Export again.".into());
    }

    let mut sources = serde_json::Map::new();
    for (n, _, kind) in &files {
        sources.insert(n.clone(), json!({"microversion": mid, "path_kind": kind}));
    }
    sources.insert(
        "manifest.json".into(),
        json!({"microversion": mid, "path_kind": "m"}),
    );
    let manifest = json!({
        "schema": BUNDLE_SCHEMA, "fetched_at": utc_now(), "fetcher": format!("onshape-export {}", env!("CARGO_PKG_VERSION")),
        "api_version": "v10",
        "document": {"host": link.host, "id": did, "name": name, "workspace_or_version": link.kind, "wvid": wid, "microversion": mid},
        "root_element": eid,
        "elements": [{"id": eid, "name": tab_row["name"], "type": "PARTSTUDIO", "files": paths}],
        "external": [], "calls": f.requests, "consistent": true, "file_sources": sources});
    let mut members: Vec<(String, Vec<u8>)> = vec![(
        "manifest.json".into(),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )];
    members.extend(files.into_iter().map(|(n, b, _)| (n, b)));
    let dir = &opts.out_dir;
    let stem = safe_name(&format!(
        "{name} - {}",
        tab_row["name"].as_str().unwrap_or("Part Studio")
    ));
    let mut out = dir.join(format!("{stem}.onshape-bundle"));
    let mut n = 2;
    let step = members
        .iter()
        .find(|(name, _)| name == &format!("{prefix}/export.step"));
    while out.exists() || (opts.save_step && step.is_some() && out.with_extension("step").exists())
    {
        out = dir.join(format!("{stem} ({n}).onshape-bundle"));
        n += 1;
    }
    f.check()?;
    let bytes = zip(&members);
    let file_size = bytes.len() as u64;
    atomic_write(&out, &bytes).map_err(|_| "Could not save the file in the chosen folder.")?;
    let step_path = if opts.save_step {
        if let Some((_, bytes)) = step {
            let path = out.with_extension("step");
            atomic_write(&path, bytes)
                .map_err(|_| "Could not save the STEP file in the chosen folder.")?;
            Some(path)
        } else {
            None
        }
    } else {
        None
    };
    Ok((out, step_path, sketch_only, file_size))
}
pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for &b in data {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
    }
    !c
}

/// A ZIP with stored entries.
pub(crate) fn zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let (mut out, mut central) = (Vec::new(), Vec::new());
    for (name, data) in entries {
        let (crc, len, off) = (crc32(data), data.len() as u32, out.len() as u32);
        let n = name.as_bytes();
        let head = |sig: u32, central: bool| {
            let mut h = Vec::new();
            h.extend(sig.to_le_bytes());
            if central {
                h.extend(20u16.to_le_bytes());
            }
            h.extend(20u16.to_le_bytes());
            h.extend(0x0800u16.to_le_bytes());
            h.extend(0u16.to_le_bytes());
            h.extend(0x0021_0000u32.to_le_bytes());
            h.extend(crc.to_le_bytes());
            h.extend(len.to_le_bytes());
            h.extend(len.to_le_bytes());
            h.extend((n.len() as u16).to_le_bytes());
            h.extend(0u16.to_le_bytes());
            if central {
                // Comment length, disk number, internal attributes, external attributes.
                h.extend([0u8; 6]);
                h.extend(0u32.to_le_bytes());
                h.extend(off.to_le_bytes());
            }
            h.extend(n);
            h
        };
        out.extend(head(0x0403_4b50, false));
        out.extend(data);
        central.extend(head(0x0201_4b50, true));
    }
    let (cd_off, cd_len) = (out.len() as u32, central.len() as u32);
    out.extend(central);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0u8; 4]);
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend(cd_len.to_le_bytes());
    out.extend(cd_off.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

/// Reads stored local entries produced by `zip`, rejecting truncated or corrupt data.
#[cfg(test)]
pub(crate) fn stored_member<'a>(zip: &'a [u8], name: &str) -> Result<Option<&'a [u8]>, String> {
    let invalid = || "The saved bundle cannot be read.".to_owned();
    let mut offset = 0usize;
    loop {
        let sig = zip.get(offset..offset + 4).ok_or_else(invalid)?;
        if sig == 0x02014b50u32.to_le_bytes() {
            return Ok(None);
        }
        if sig != 0x04034b50u32.to_le_bytes() {
            return Err(invalid());
        }
        let h = zip.get(offset..offset + 30).ok_or_else(invalid)?;
        let u16_at = |i| u16::from_le_bytes([h[i], h[i + 1]]) as usize;
        let u32_at = |i| u32::from_le_bytes(h[i..i + 4].try_into().unwrap());
        if u16_at(6) != 0x0800 || u16_at(8) != 0 || u32_at(18) != u32_at(22) {
            return Err(invalid());
        }
        let start = offset
            .checked_add(30 + u16_at(26) + u16_at(28))
            .ok_or_else(invalid)?;
        let end = start.checked_add(u32_at(18) as usize).ok_or_else(invalid)?;
        let entry_name = zip
            .get(offset + 30..offset + 30 + u16_at(26))
            .ok_or_else(invalid)?;
        let data = zip.get(start..end).ok_or_else(invalid)?;
        if crc32(data) != u32_at(14) {
            return Err(invalid());
        }
        if entry_name == name.as_bytes() {
            return Ok(Some(data));
        }
        offset = end;
    }
}

/// Check the fixed ZIP end record written by this exporter without reading payloads.
pub(crate) fn valid_tail(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let Ok(len) = file.metadata().map(|m| m.len()) else {
        return false;
    };
    if len < 22 || file.seek(SeekFrom::End(-22)).is_err() {
        return false;
    }
    let mut tail = [0; 22];
    if file.read_exact(&mut tail).is_err() {
        return false;
    }
    let u16_at = |i| u16::from_le_bytes(tail[i..i + 2].try_into().unwrap());
    let u32_at = |i| u32::from_le_bytes(tail[i..i + 4].try_into().unwrap()) as u64;
    tail[..4] == 0x06054b50u32.to_le_bytes()
        && u16_at(4) == 0
        && u16_at(6) == 0
        && u16_at(8) == u16_at(10)
        && u16_at(10) > 0
        && u16_at(20) == 0
        && u32_at(12) + u32_at(16) == len - 22
}

/// Read one stored member, seeking past other payloads.
pub(crate) fn read_member(path: &Path, name: &str) -> Result<Option<Vec<u8>>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let invalid = || "The saved bundle cannot be read.".to_owned();
    let mut file = std::fs::File::open(path).map_err(|_| invalid())?;
    let len = file.metadata().map_err(|_| invalid())?.len();
    loop {
        let mut h = [0; 30];
        file.read_exact(&mut h[..4]).map_err(|_| invalid())?;
        if h[..4] == 0x02014b50u32.to_le_bytes() {
            return Ok(None);
        }
        if h[..4] != 0x04034b50u32.to_le_bytes() {
            return Err(invalid());
        }
        file.read_exact(&mut h[4..]).map_err(|_| invalid())?;
        let u16_at = |i| u16::from_le_bytes(h[i..i + 2].try_into().unwrap());
        let u32_at = |i| u32::from_le_bytes(h[i..i + 4].try_into().unwrap());
        if u16_at(6) != 0x0800 || u16_at(8) != 0 || u32_at(18) != u32_at(22) {
            return Err(invalid());
        }
        let mut entry = vec![0; u16_at(26) as usize];
        file.read_exact(&mut entry).map_err(|_| invalid())?;
        file.seek(SeekFrom::Current(u16_at(28) as i64))
            .map_err(|_| invalid())?;
        let size = u32_at(18) as u64;
        let start = file.stream_position().map_err(|_| invalid())?;
        if start.checked_add(size).is_none_or(|end| end > len) {
            return Err(invalid());
        }
        if entry == name.as_bytes() {
            let mut data = Vec::new();
            file.take(size)
                .read_to_end(&mut data)
                .map_err(|_| invalid())?;
            if data.len() as u64 != size || crc32(&data) != u32_at(14) {
                return Err(invalid());
            }
            return Ok(Some(data));
        }
        file.seek(SeekFrom::Current(size as i64))
            .map_err(|_| invalid())?;
    }
}
