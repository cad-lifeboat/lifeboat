Run the UI tests with Node 22 or newer:

```sh
node --test --experimental-test-isolation=none --test-reporter=tap ui/app.test.cjs
```

Use both flags when diagnosing failures. TAP includes assertion messages and
expected/actual values. Disabling process isolation avoids environments where
the child test process loses its assertion diagnostics and only reports
“test failed”. This suite has one file and creates a fresh VM for each app.

The four HTTP download tests bind an ephemeral port on 127.0.0.1. If binding
returns EPERM or EACCES they report `skipped: no local sockets`. Other listen
errors and failures after listening still fail the test. Helper tests inject
listen outcomes and need no sockets themselves.
