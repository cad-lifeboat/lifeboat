## Large Onshape exports

Onshape gives each account a daily allowance of requests, shared with your own work in Onshape. A very large export could use it up, and CAD Lifeboat then marked every remaining Part Studio as failed. Now:

- **It stops before the allowance runs out**, leaving a reserve for your own work in Onshape, and says to run it again tomorrow. The next run carries on where it stopped; what was saved is kept.
- **When Onshape asks for a long wait** (more than 15 minutes), it stops and says until when, instead of trying every hour.
- **After five identical refusals in a row** it stops instead of going through the rest; those are not counted as failed.
- **Slower pace:** a new choice spaces requests six seconds apart instead of two (remembered).
- **`lifeboat-onshape.log`** in the output folder lists every Part Studio and assembly with its result, the reason when it failed and Onshape's status code.
- Onshape's own reason is shown when its STEP export fails, and runs of more than 200 items show a notice first.
