# Restman

A native API client for Postman v2.1 collections, built with Rust and egui.

Early development. The app opens a collection and browses its requests, and
`restman run` runs them from the command line, scripts and tests included.
Sending and editing in the app are not built yet; see [PLAN.md](PLAN.md).

## Use

```sh
make run ARGS="path/to/collection.json"
restman run api.json -e dev.json --env-var token=abc
restman run api.json -d rows.csv -r cli,junit   # once per row, with a JUnit file
make check     # what CI runs: format, clippy, tests
make bundle    # target/Restman.app (macOS)
make help      # everything else
```

## Layout

| Path | Contents |
| --- | --- |
| `crates/collection` | Collection and environment model; writes files back without losing data |
| `crates/engine` | Variables, auth, bodies, HTTP and the collection run loop |
| `crates/sandbox` | Runs scripts with Postman's own sandbox in QuickJS |
| `crates/store` | Loading and atomic saving |
| `crates/test-server` | Recording HTTP server used by tests |
| `src` | Desktop app and command line |
| `xtask` | macOS bundling and version bumps |

## Differences from Postman

Requests and test results are compared with Newman's. Known gaps: only No Auth,
Basic, Bearer and API key authentication; HTTP/1.1 only; no proxy or client
certificates; `/./` and `/../` in paths are collapsed; and only the common
`{{$random…}}` variables exist.

Scripts cannot use `crypto.subtle`, `Intl`, `pm.vault`, `pm.require` packages or
`pm.execution.runRequest`. A script that throws while an asynchronous test is
pending fails the run; Newman 6.2 ignores the error.

To check that your own exports survive a read and write unchanged:

```sh
cargo run -p restman-collection --example round_trip -- *.json
```

Scripts run in Postman's sandbox, licensed under Apache 2.0; `restman licenses`
prints the license.
