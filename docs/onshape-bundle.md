# Onshape bundle format

A `.onshape-bundle` is a ZIP archive for one Part Studio. The current schema
identifier is `onshape-bundle/1` (`BUNDLE_SCHEMA`). Readers should accept unknown
fields in a supported schema. Additive optional fields may keep this identifier;
removing fields, changing types or meanings, or changing required layout needs a
new schema identifier. This is the compatibility policy for future changes.

An export writes a page for people beside each bundle, `<same name>.history.html`. It is made from the bundle alone and is
no part of the format: see [Pages to read a history](cli.md#pages-to-read-a-history).

An export also saves one file about each document, beside the bundles: see [the file about each document](document-file.md).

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
7. `partstudios/<id>/parts.json`, if its optional request succeeds.
8. `partstudios/<id>/sketches.json`.
9. `partstudios/<id>/featurescript-final.json` (the final topology response).
10. `partstudios/<id>/export.step`, when a STEP export is produced.

The JSON payloads other than the manifest and bodydetails index are saved API
responses, not normalized records. Bodydetails snapshots are selected around
features needing topology and certain body-creating operations. An index equal
to the feature count means after the last feature, wherever the user left the end
mark. When the end mark is before the last feature, `elements[].end_mark` gives
the features before it (`after_step`) and all features (`steps`). That snapshot
is always there then, with the finished shape. The STEP file and the final
topology response stop at the mark. Up to version 0.2.0 that snapshot shows the
design at the end mark instead, and up to version 0.2.2 it can be left out. A
later export into the same folder replaces or adds that snapshot in such a file,
if the design did not change since. It updates the manifest and the index to
match, and keeps everything else. The
manifest's `fetcher` still names the version that saved the file, and
`repaired_by` names the one that completed it.
The index can be empty.
The final topology response is linked by `elements[].files.featurescript`.

A nonempty feature list containing only suppressed features, sketches, and
variable assignments is treated as sketch-only and has no STEP member. An empty
feature list still attempts STEP export unless the parts response is an empty
JSON array. An empty parts array suppresses STEP regardless of feature types;
a missing or unrecognized parts response does not establish that there are no
parts. When saving a separate STEP copy is enabled, the same bytes are also saved beside the bundle with the same stem and
`.step` extension. Disabling that copy does not remove the archive member.
Names are sanitized and collisions get a numeric suffix. The archive and sidecar
are committed separately: an error saving the sidecar can leave a valid bundle.

The output folder can also contain `lifeboat-onshape.log` and
`.onshape-export-state.json`. These are local export bookkeeping, not ZIP
members. See the [support log format](../crates/onshape-export/README.md#support-log-format)
for hashed item ids, outcomes, byte sizes, and elapsed seconds.

## Manifest fields

The following table is also the field contract checked by the writer test.
`[]` denotes each array item; `*` denotes each key in a member-name map.
Optional fields are absent, not null. All other rows are required. Empty arrays
and maps have no items. Required means emitted by the current writer; older
`onshape-bundle/1` bundles can lack `omitted`, `featurescript`, and the newer
provenance fields `source`, `size`, and `crc32`. Readers supporting older bundles
should tolerate those absences. The element name is copied from the API and can
be null (or another JSON value); `any` deliberately makes no stronger promise.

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
| document.workspace_or_version | string | required | `w` for workspace, `v` for version, or `m` for microversion. |
| document.wvid | string | required | Workspace, version, or microversion identifier. |
| document.workspace_name | string | optional | Name of the workspace. Present only when an export of all documents saved it as a workspace beside the default one. |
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
| elements[].files.parts | string | optional | Parts response member path. |
| elements[].files.featurescript | string | optional | Final topology response member path. Absent for a Part Studio with no feature and no part. |
| elements[].files.sketches | string | required | Sketches member path. |
| elements[].files.step | string | optional | STEP member path. |
| external | array | required | Currently empty; external dependencies are not bundled. |
| omitted | array | required | Optional responses unavailable from Onshape; empty when none were omitted. |
| omitted[] | object | required | One unavailable optional member. |
| omitted[].member | string | required | Member path that was not saved. |
| omitted[].status | integer | required | HTTP status, currently 404, or 0 when the response was not asked for. |
| omitted[].source | string | required | API path requested, without query parameters. |
| omitted[].microversion | string | required | Captured document microversion. |
| omitted[].note | string | required | Short explanation of the missing data. |
| calls | integer | required | Fetcher request count at manifest creation, including retries and prior work in that fetcher. |
| consistent | boolean | required | Currently true after the final microversion comparison succeeds. |
| file_sources | object | required | Provenance keyed by every member name, including manifest.json. |
| file_sources.* | object | required | Provenance record. |
| file_sources.*.microversion | string | required | Captured document microversion. |
| file_sources.*.path_kind | string | required | `m` for microversion paths and the manifest; `w` for variables; original `w` or `v` for STEP. |
| file_sources.*.source | string | required | API path or `generated` for the manifest. |
| file_sources.*.size | integer | optional | Byte count; present for every member except the manifest. |
| file_sources.*.crc32 | integer | optional | Unsigned CRC-32; present for every member except the manifest. |

There is no top-level `files` field: file pointers belong to each element.
Every provenance record has `source`. It is an API path without query parameters,
except `manifest.json`, whose source is `generated`. The generated bodydetails
index uses the bodydetails API path as its source. All records except the
manifest have `size` (byte count) and `crc32` (unsigned CRC-32 integer, not hex
text). The manifest omits its own size and checksum to avoid self-reference.
The STEP record describes the archive member and the identical separate copy;
there is no additional sidecar record. Skipping STEP for a Part Studio with no
parts or only sketches does not add an `omitted` record. `path_kind` is the writer's provenance
label, not necessarily the literal API path kind: variables use the original
workspace/version endpoint even when the label is `w`.
`consistent` records a before/after microversion check, not an atomic server
snapshot of those endpoints or a guarantee that external dependencies were saved.

### History taken from an earlier bundle

Onshape allows only about 100 feature lists and 100 topology evaluations, then it
needs hours. So a new bundle takes `features.json` and
`featurescript-final.json` from a bundle saved before, without asking again,
only when all of this is so:

- It is the same tab of the same document, and the tab has the same revision
  (`microversionId` in the list of tabs).
- The feature list shows that nothing outside the tab takes part. It has no
  derived or imported part, custom feature, variable in an expression, or
  reference to another tab or document.
- The same request would be sent, and the saved member has its size and checksum.

Everything else in the bundle is asked for as always. When the revision of the
tab is known, `elements[].microversionId` records it, and the file sources of
these two members have `request_crc32`, the CRC-32 of the query or the script.
The file source of a reused member keeps the `microversion` and `source` it was
asked with, so they can be of an earlier document revision. So can the
`sourceMicroversion` field inside the reused response.

A Part Studio whose feature list and parts list are both empty is not evaluated.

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
Check provenance sizes and CRC-32 values against payloads where present.
Check that omitted members are absent and their optional pointers are absent.
Compare a separate STEP copy with the archive member if using the copy.

The built-in `valid_tail` check only checks the fixed end record and directory
bounds. `read_member` checks the selected payload's size and CRC while seeking
past others. Neither is a complete archive verifier. ZIP CRC detects accidental
corruption, not authenticity.

### Output disk space

Before requesting exports, Lifeboat checks the space available to the current user
on the output folder's disk. Below **1 GiB** it warns that the disk may fill; this
is a cushion, not a prediction of export size. If the check is unavailable, it
warns and continues. It checks again before each item and stops when no space
remains. Disk-full errors while saving also stop the run immediately. Finished
files are kept; free space or select another folder before trying again.
An output folder that disappears (a disconnected drive, for example) stops the run too.
All of this is without `--wait-for-allowance`. With it, as in the app, the run waits until the same folder can be used
again: see [What ends an export that waits](cli.md#what-ends-an-export-that-waits).
