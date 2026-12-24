# Checking a real account

For maintainers. Some answers of Onshape are known only from its documentation: lists of parts,
translated drawings, named versions, document details, folders, and more. The tests use a made-up
server, so they cannot show what Onshape really sends. Before a release that changes a request, run
this once on a real account:

```
onshape-export --check-account DIR [--with-history] [--keep-browser] [--profile DIR] [--state FILE] [--host NAME.onshape.com]
```

It opens the same browser window as an export and uses the same sign-in and the same request code. It
asks for each kind of answer once and takes a few minutes. The command is not in `--help` and not in the
window.

## What it does

1. It reads up to three pages of the document list, and one folder.
2. It looks for one example of each kind: a Part Studio with parts, an assembly, a drawing, an uploaded
   file, a Feature Studio, a Variable Studio, and a document with a named version. It lists the tabs of up
   to 12 documents, asks up to 5 of them for their versions, and asks up to 5 Part Studios for their parts.
3. It asks for every other kind once, with these examples.

`--keep-browser` uses the browser window of this sign-in that is already open, and leaves it open. Closing
it would end the sign-in. Use it only when no export runs with this sign-in: the check cannot see that.

It changes nothing in Onshape: translated files are not stored in the document. Files go to a temporary
folder below `DIR`, `lifeboat-check-` with two numbers. Each is checked as an export checks it and then
removed, and so is the folder. If the program was killed, you can delete that folder.

`--with-history` also asks for the feature list, the faces and edges, the body details, and the
sketches of one Part Studio. Onshape gives out only few of these, so leave them for last.

## What it prints

One line for each kind, for example:

```
part properties: OK, HTTP 200
workspaces: not there
DWG of a drawing: refused, HTTP 429, Onshape's limit: wait 3600 s
named versions: different than expected, HTTP 200; missing: [].createdAt
```

| Result | Meaning |
| --- | --- |
| OK | The answer has every field that the export needs, and a file is whole. |
| different than expected | A field is missing or has another type, a file is not what it should be, or Onshape answered with an error. |
| refused | Onshape reported a limit or gave no access. |
| not there | The documents that were looked at have no example. |
| not asked | Finding an example did not work, so there may be one. |

A field that is "not needed and not seen" is no fault: the export also works without it. `[]` stands
for each row of a list.

The lines never have a name, an id, an address, or another value from the account in them. They only have
names of fields that the code reads, HTTP statuses, and numbers about limits. So they can go into an issue.

## Limits

- A refusal ends its kind, also when Onshape did not say how long to wait. After a limit, the same request
  is not sent again in another format or for a version either.
- A wait that Onshape stated to an export with the same state file, or that the export planned, holds
  here too. The check does not write that file.
- When few requests of a kind are left, it pauses like an export, for up to about 7 minutes.
- It does not start while an export uses the same folder, or, without `--keep-browser`, the same sign-in.

## Exit codes

It exits with 0 when everything that is there is as expected, with 130 when it was stopped, with 2 for
wrong arguments, and with 1 otherwise.

## Adding a kind

The kinds are the table `KINDS` in `crates/onshape-export/src/account_check.rs`. Add one row: its name,
the example it needs, the request, and the fields that the new code reads. Use the query or body of the
export itself, not a copy. Then add the kind to the made-up account in `account_check_tests.rs`. The
tests fail until a changed field of the new kind is covered, and when the request is not one that an
export sends.
