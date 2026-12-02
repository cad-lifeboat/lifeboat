# Onshape bundle format

A `.onshape-bundle` is a ZIP archive for one Part Studio. The current schema
identifier is `onshape-bundle/1` (`BUNDLE_SCHEMA`). Readers should accept unknown
fields in a supported schema. Additive optional fields may keep this identifier;
removing fields, changing types or meanings, or changing required layout needs a
new schema identifier. This is the compatibility policy for future changes.

## Archive layout

Entries use UTF-8 names and ZIP method 0 (stored, without compression). There
are no directory entries, extra fields, comments, data descriptors, or ZIP64
records. Local entries and central directory entries have the same order:

1. `manifest.json` (pretty printed UTF-8 JSON).
2. `partstudios/<id>/features.json` (the feature-list response).
3. `partstudios/<id>/bodydetails/<index>.json`, in ascending numeric index order.
4. `partstudios/<id>/bodydetails/index.json` (an array of integer indices).
5. `partstudios/<id>/configuration.json`, if its optional request succeeds.
6. `partstudios/<id>/variables.json`, if its optional request succeeds.
7. `partstudios/<id>/sketches.json`.
8. `partstudios/<id>/featurescript-final.json` (the final topology response).
9. `partstudios/<id>/export.step`, when a STEP export is produced.

The JSON payloads other than the manifest and bodydetails index are saved API
responses, not normalized records. Bodydetails snapshots are selected around
features needing topology and certain body-creating operations. An index equal
to the feature count means the final rollback position. The index can be empty.
The final topology response has no separate `elements[].files` pointer.

A nonempty feature list containing only suppressed features, sketches, and
variable assignments is treated as sketch-only and has no STEP member. An empty
feature list still attempts STEP export. When saving a separate STEP copy is
enabled, the same bytes are also saved beside the bundle with the same stem and
`.step` extension. Disabling that copy does not remove the archive member.
Names are sanitized and collisions get a numeric suffix. The archive and sidecar
are committed separately: an error saving the sidecar can leave a valid bundle.

## Manifest fields

The following table is also the field contract checked by the writer test.
`[]` denotes each array item; `*` denotes each key in a member-name map.
Optional fields are absent, not null. All other rows are required. Empty arrays
and maps have no items. The element name is copied from the API and can be null
(or another JSON value); `any` deliberately makes no stronger promise.

| Field | JSON type | Presence | Meaning |
| --- | --- | --- | --- |
| schema | string | required | Format identifier, currently `onshape-bundle/1`. |
| fetched_at | string | required | UTC export timestamp, `YYYY-MM-DDTHH:MM:SSZ`. |
| fetcher | string | required | `onshape-export` followed by the package version. |
| api_version | string | required | API version, currently `v10`. |
| document | object | required | Source document identity. |
| document.host | string | required | Source host. |
| document.id | string | required | Document identifier. |
| document.name | string | required | Document name or the exporter's fallback. |
| document.workspace_or_version | string | required | `w` for workspace or `v` for version. |
| document.wvid | string | required | Workspace or version identifier. |
| document.microversion | string | required | Microversion captured for this export. |
| root_element | string | required | Exported Part Studio identifier. |
| elements | array | required | One exported element. |
| elements[] | object | required | Element record. |
| elements[].id | string | required | Same identifier as root_element. |
| elements[].name | any | required | Element name as returned by the API. |
| elements[].type | string | required | `PARTSTUDIO`. |
| elements[].files | object | required | Named entry points within the archive. |
| elements[].files.features | string | required | Feature-list member path. |
| elements[].files.bodydetails | string | required | Bodydetails index member path. |
| elements[].files.configuration | string | optional | Configuration member path. |
| elements[].files.variables | string | optional | Variables member path. |
| elements[].files.sketches | string | required | Sketches member path. |
| elements[].files.step | string | optional | STEP member path. |
| external | array | required | Currently empty; external dependencies are not bundled. |
| calls | integer | required | Fetcher request count at manifest creation, including retries and prior work in that fetcher. |
| consistent | boolean | required | Currently true after the final microversion comparison succeeds. |
| file_sources | object | required | Provenance keyed by every member name, including manifest.json. |
| file_sources.* | object | required | Provenance record. |
| file_sources.*.microversion | string | required | Captured document microversion. |
| file_sources.*.path_kind | string | required | `m` for microversion paths; `w` for variables and STEP. |

There is no top-level `files` field: file pointers belong to each element.
The writer emits no `source`, `size`, or `crc32` provenance fields and no omission
notes. Sizes and CRC-32 checksums exist in ZIP headers. `path_kind` is the writer's
provenance label, not necessarily the literal API path kind: variables and STEP
use the original workspace/version endpoint even when the label is `w`.
`consistent` records a before/after microversion check, not an atomic server
snapshot of those endpoints or a guarantee that external dependencies were saved.

## Reader verification

Reject unsupported schema identifiers. Use a ZIP reader to validate the end
record, central directory, local headers, entry sizes, and CRC-32 of every
payload. Reject duplicate names, absolute paths, and parent traversal paths;
apply resource limits before allocating or extracting. Do not trust paths from
the manifest as filesystem destinations.

Parse the manifest and check required fields and types above. Check that the
root matches the single element, every file pointer resolves to a member, every
member has provenance, and the bodydetails index resolves to its numbered
members. Verify expected constants and source microversions. A missing optional
pointer means that data was not saved; it does not mean the source had no data.
Compare a separate STEP copy with the archive member if using the copy.

The built-in `valid_tail` check only checks the fixed end record and directory
bounds. `read_member` checks the selected payload's size and CRC while seeking
past others. Neither is a complete archive verifier. ZIP CRC detects accidental
corruption, not authenticity.
