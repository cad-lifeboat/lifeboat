# Holding an export

Another program on this computer can hold a running Onshape export of the CAD Lifeboat window. A backup or a test may want that. While it is held, CAD Lifeboat asks Onshape for nothing, except every 30 minutes whether you are still signed in. The browser stays open and everything saved stays. If Onshape ends the sign-in meanwhile, the page and a notification say so. The page of the export shows the reason and, if there is one, the time.

Write `onshape-hold.json` into the app data folder of CAD Lifeboat (the folder that has `onshape-browser-profile` in it):

```json
{ "reason": "Paused by a test on this computer", "until": 1798000000000 }
```

- `reason`: a short sentence for the person at the computer. Required; at most 200 characters are shown.
- `until`: milliseconds since 1970. Optional: without it, the export is held until the file is removed.

Write a temporary file beside it and rename it, so that CAD Lifeboat never reads half of it. The hold takes effect before the next request and ends within a second after the time has passed or the file was removed. A file that cannot be read holds nothing. CAD Lifeboat never writes or removes this file. Exports started by other programs (see [the job protocol](job-protocol.md)) are not held.
