# Restman

A native API client for Postman v2.1 collections, built with Rust and egui.

Early development. The app opens, edits, sends, runs and saves collections, and
`restman run` runs them from the command line, scripts and tests included. See
[PLAN.md](PLAN.md) for what comes next.

## Use

```sh
make run ARGS="path/to/collection.json"
restman run api.json -e dev.json --env-var token=abc
restman run api.json -d rows.csv -r cli,junit   # once per row, with a JUnit file
make check     # what CI runs: format, clippy, tests
make bundle    # target/Restman.app (macOS)
make help      # everything else
```

## In the app

- Edits change the open collection; Save writes it back to its file. If another
  program changed the file meanwhile, you are asked first.
- Variables set by scripts last until you close the app. They stay out of your
  files unless you choose Keep in the environment or collection editor.
- Clicking a request opens a preview, which the next click replaces. Editing,
  sending or double-clicking keeps it open.
- File > Run collection, or Run folder in a folder's menu, sends many requests in
  order, optionally once per row of a data file. Results can be exported as JSON
  or JUnit.
- Paste a cURL command into an empty address, or use File > Import cURL. Code
  turns a request into cURL, JavaScript or Python.
- Requests outside a collection stay in their tab until you save them, which adds
  them to the collection.
- The files you had open are reopened at the next start.
- History keeps the last 200 requests you sent, as they were, including any
  credentials typed into them. It is stored unencrypted in a file only your user
  account can read: `~/Library/Application Support/Restman` on macOS,
  `%APPDATA%\Restman` on Windows, `~/.local/share/restman` on Linux.
- Files named in request bodies are looked up next to the collection file.

| Shortcut (Ctrl on Windows and Linux) | |
| --- | --- |
| Cmd+Enter | Send |
| Cmd+S, Cmd+Shift+S | Save, save as |
| Cmd+N, Cmd+O | New request, open collection |
| Cmd+W | Close tab |

## Layout

| Path | Contents |
| --- | --- |
| `crates/collection` | Collection and environment model; writes files back without losing data |
| `crates/engine` | Variables, auth, bodies, HTTP and the collection run loop |
| `crates/sandbox` | Runs scripts with Postman's own sandbox in QuickJS |
| `crates/convert` | cURL import and code generation |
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
