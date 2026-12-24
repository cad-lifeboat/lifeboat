# The file about each document

An Onshape export saves one small JSON file for each document, `<document> - document.json`, beside the document's other files. When files are sorted into folders, it is in the document's folder. A file that is already saved stays where it is. It says what the document is. The files of the tabs hold the work itself.

## What is in it

| Field | Meaning |
| --- | --- |
| `schema` | `lifeboat-document/1`. |
| `id` | The document. |
| `url` | Its address. |
| `name`, `description`, `owner` | As Onshape gives them. `owner` is a name. |
| `created`, `changed` | The dates Onshape gives. |
| `tags`, `labels` | Only when the document has them. |
| `workspace` | The workspace (or version) that was exported: `id`, `kind`, and `name` when known. |
| `microversion` | The revision of that workspace when the file was last completed. |
| `versions` | Each version: `id`, `name`, `description`, `created`, and `microversion`. A version that was saved also has `files`: each with the `tab` and the `file` that holds it. A `file` is a path below the output folder, written with `/`. The file of a tab that did not change can be named after another version or be one of the current state. |
| `tabs` | Each tab: `id`, `name`, `kind`, `saved`, and a `note` that says why not. `folder` when the list of tabs names one. `workspace` and `workspaceId` for another workspace. |
| `missing` | What could not be asked, and why. Empty when the file is complete. |
| `onshape` | A few more fields of Onshape's answer. |

Only fields on a fixed list are taken from Onshape's answers. E-mail addresses, access tokens, and lists of people a document is shared with are not saved. The description and other text that you wrote are saved as they are.

The file has names of your documents and tabs in it. Keep it as private as the other files.

## Requests

At most two for each document: one for the document and one for its versions. An export of all your documents usually needs only the second, because the list of documents already says the rest. They are sent when the document is looked at, so in the first round of a large export. They count against Onshape's limits like all other requests. A document whose file is complete and whose revision is the same is not asked about again.

A request that Onshape refuses, or answers in a way this app cannot read, fails nothing. The file says what is missing, and a later export asks again. After five such requests in a row, the run stops asking for these files.

## When it is written again

When the document changed, when a later export saved more of it, or when something that was missing arrived. Only a file that is still as the export wrote it is replaced. If you changed it, it stays, and the new one gets a new name. A renamed document keeps the name of its file.

Some changes, such as a new version, may leave the revision as it was. The file then shows them after the next change to the document.

The progress file has a small list beside it (`<state>.documents`) with the name (relative to the output folder) and checksum of each of these files. See [the state file guide](onshape-state.md).
