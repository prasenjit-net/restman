# Restman

A native API client for Postman v2.1 collections, built with Rust and egui.

Early development. The app opens a collection and browses its requests, and
`restman run` sends them from the command line. Scripts and tests, and sending
and editing in the app, are not built yet; see [PLAN.md](PLAN.md).

## Use

```sh
make run ARGS="path/to/collection.json"
restman run api.json -e dev.json --env-var token=abc
make check     # what CI runs: format, clippy, tests
make bundle    # target/Restman.app (macOS)
make help      # everything else
```

## Layout

| Path | Contents |
| --- | --- |
| `crates/collection` | Collection and environment model; writes files back without losing data |
| `crates/engine` | Variables, auth, bodies, HTTP and the collection run loop |
| `crates/store` | Loading and atomic saving |
| `crates/test-server` | Recording HTTP server used by tests |
| `src` | Desktop app and command line |
| `xtask` | macOS bundling and version bumps |

## Differences from Postman

Requests are compared with Newman's on the wire. Known gaps: only No Auth,
Basic, Bearer and API key authentication; HTTP/1.1 only; no proxy or client
certificates; `/./` and `/../` in paths are collapsed; and only the common
`{{$random…}}` variables exist.

To check that your own exports survive a read and write unchanged:

```sh
cargo run -p restman-collection --example round_trip -- *.json
```
