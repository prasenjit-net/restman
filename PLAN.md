# Restman plan

A native, open-format alternative to the Postman app: one `restman` executable
that reads and writes Postman v2.1 collections, with a request engine written
in Rust that behaves like Postman's.

| Command | Mode |
| --- | --- |
| `restman [FILE]` | Desktop app (egui) |
| `restman run FILE` | Command-line runner with Newman-style options |

## Decisions

- **Format:** Postman v2.1 first. Files are never damaged: unknown fields, key
  order and indentation survive a save. The multi-file v3 YAML format may
  follow later; no published schema was found for it.
- **One engine:** the app and the runner only display the events the engine
  reports, so both behave the same.
- **Lumen:** used as a visual reference and as the source of the build,
  packaging and CI helpers. It is not a dependency.
- **Compatibility:** postman-runtime and Newman are the reference. Behavior is
  checked by running the same collection through Newman and Restman.
- **Scripts are untrusted:** they get no file or process access, and run with
  time and memory limits.

## Structure

| Path | Role |
| --- | --- |
| `crates/collection` | Collection and environment model; no I/O |
| `crates/store` | Loading and atomic saving |
| `crates/engine` | Variables, auth, bodies, HTTP, proxies, run loop |
| `crates/sandbox` | JavaScript runtime and the `pm.*` API |
| `crates/convert` | cURL import and code generation |
| `crates/test-server` | Recording HTTP server used by tests |
| `src` | Desktop app and command line |
| `xtask`, `packaging` | Bundling, version bumps, installers |

## Milestones

### 1. Collections — done

Read and write v2.1 collections and environments without losing data; a small
window that browses a collection; build, packaging and CI helpers.

### 2. Engine and basic runner — done

Variables, all body types, No Auth, Basic, Bearer and API key, redirects,
cookies, compression, timeouts, TLS, and `restman run`.

### 3. Scripts and full runner — done

- Pre-request and test scripts: collection, then folder, then request.
- `pm.test`, `pm.expect`, `pm.response`, variable scopes, `pm.sendRequest`,
  `pm.cookies`, `pm.execution`, and the bundled `require()` libraries.
- Data files (CSV and JSON), one iteration per row.
- Reports: terminal, JSON and JUnit. Failed tests fail the run.
- *Done when* results match Newman's on the same collections.

### 4. App: sending requests — done

- Request tabs with editors for parameters, headers, auth, body and scripts.
- Response viewer: body, headers, cookies, tests, timings.
- Environments, and saving changes back to the collection file.
- *Done when* a collection can be created, edited, sent and saved in the app.

### 5. App: extras — done

- Runner view: a collection or folder, chosen requests, iterations, data files,
  results per request, JSON and JUnit export.
- History, a console across tabs and runs, and requests outside a collection.
- cURL import; code for cURL, JavaScript and Python.
- The files that were open are reopened at the next start.

### 6. More auth, networking and release

- OAuth 2.0, Digest and AWS Signature authentication — done.
- Client certificates, proxies, HTTP/2 — done.
- macOS disk image — built and tried by hand.
- Linux packages — tried on Debian 12 and Fedora (ARM64); the tests pass on
  Linux.
- Windows installer — open: the release workflow builds it, but it has never run.

## Not planned for the first version

An MCP server, cloud sync, team workspaces, mock servers, monitors, gRPC,
WebSocket, and a GraphQL schema explorer. GraphQL request bodies are supported.

## Known risks

- **Script compatibility** is the hardest part, since collections rely on many
  corners of Postman's JavaScript environment.
- **Windows** has never been built or tried; CI is set up to do so.
