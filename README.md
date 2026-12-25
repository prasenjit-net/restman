# Restman

A native API client for Postman v2.1 collections, built with Rust and egui.

Early development. Today it opens a collection and browses its requests.
Sending requests, scripts, the `restman run` command-line runner, the
`restman mcp` server, and editing in the app are planned but not built yet.

## Use

```sh
make run ARGS="path/to/collection.json"
make check     # what CI runs: format, clippy, tests
make bundle    # target/Restman.app (macOS)
make help      # everything else
```

## Layout

| Path | Contents |
| --- | --- |
| `crates/collection` | Collection and environment model; writes files back without losing data |
| `crates/store` | Loading and atomic saving |
| `src` | Desktop app and command line |
| `xtask` | macOS bundling and version bumps |

To check that your own exports survive a read and write unchanged:

```sh
cargo run -p restman-collection --example round_trip -- *.json
```
