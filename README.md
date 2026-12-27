# Restman

A native API client for Postman v2.1 collections, built with Rust and egui.

Early development. The app opens, edits, sends, runs and saves collections, and
`restman run` runs them from the command line, scripts and tests included. Both
also do [load tests](#load-tests). See [ROADMAP.md](ROADMAP.md) for what comes
next.

![A request with its parameters, the JSON response below it and the same request as a cURL command](docs/screenshots/showcase.png)

## Use

```sh
make run ARGS="path/to/collection.json"
restman run api.json -e dev.json --env-var token=abc
restman run api.json -d rows.csv -r cli,junit   # once per row, with a JUnit file
make check     # what CI runs: format, clippy, tests
make bundle    # target/Restman.app (macOS)
make screenshots  # redraw the pictures on this page
make help      # everything else
```

To try it out, open or run the sample collections. They send requests to
[JSONPlaceholder](tests/collections/jsonplaceholder.postman_collection.json) and
[httpbin](tests/collections/httpbin.postman_collection.json), so they need
internet access:

```sh
restman run tests/collections/jsonplaceholder.postman_collection.json
restman run tests/collections/httpbin.postman_collection.json
```

The runner takes Newman's `--ssl-client-cert`, `--ssl-client-key`,
`--ssl-client-passphrase`, `--ssl-client-cert-list` and `--ssl-extra-ca-certs`,
as well as `--proxy` and `--http-version`. `HTTP_PROXY`, `HTTPS_PROXY` and
`NO_PROXY` are respected.

## Load tests

`restman load` sends a collection's requests as many users at once, scripts
included, and reports response times, failures and throughput:

```sh
restman load api.json --users 50 --ramp-up 30s --duration 5m
restman load api.json --setup "Log in" --fail-if "p95>500ms" --fail-if "failed>1%"
restman load api.json --rate 200/s --duration 5m --abort-if "failed>20%"
restman load --config load.yaml --report result.json --html result.html
```

- A request fails without a response, or if a test in its post-response script
  does. Any status counts as a response; test for it in a script.
- Response times are HTTP only. Scripts and opening connections do not count.
- Every iteration starts with the same variables and cookies, so nothing leaks
  into the next one. `--setup` runs a login once for all, and `--keep user` lets
  each user stay logged in.
- `--rate` starts iterations at a fixed rate, however slow the server is, with as
  many users as that needs. The report tells if some started late.
- `--abort-if` ends a hopeless test early.
- `--html` writes the report as a web page to send to others.
- The exit code is 1 if a request failed or a limit was broken, for use in CI.

A YAML file can hold any of the options by their long names. `${NAME}` is taken
from the environment, so that it can be shared without secrets:

```yaml
collection: shop.postman_collection.json
env-var:
  api_key: ${SHOP_API_KEY}
stage:
  - 1m: 50
  - 5m: 50
  - 30s: 0
fail-if:
  - p95>500ms
  - failed>1%
```

`restman load --help` lists everything. A test has at most 1,000 users, and starts
at most 1,000 iterations a second with `--rate`. Only test servers you are
allowed to.

The app does the same in its Load tab. Choose *Load test…* from the menu of a
collection, folder or request, or the gauge at the left edge:

![The report of a failed load test: the broken limit, key numbers, and charts of requests and response times](docs/screenshots/load-report.png)

- Each test is a process of its own, so several can run at once while you go on
  working. Stop one with its button; quitting the app stops them all, after
  asking.
- Click a request in the report to see only its failures, tests, status codes
  and response times. Point at a chart to read the values of that second.
- *Compare* shows what changed since an earlier test, for each request.
- The latest 100 reports are kept. *Open report…* also shows those that
  `restman load --report` has written, for example in CI.
- *Save as YAML…* and *Copy command* take the settings to the command line.

## In the app

Request and response side by side, with part of the JSON folded:

![Request on the left, response on the right](docs/screenshots/across.png)

Cmd+K finds any request or command:

![The search box listing requests that match "ship"](docs/screenshots/palette.png)

The light theme, with an environment's values and the console open:

![The app in its light theme](docs/screenshots/light.png)

- Several collections can be open at once. Each request uses the variables and
  auth of its own collection. Save or close one from its menu in the sidebar.
- Edits stay in the app until Save writes them back to the file. If another
  program changed the file meanwhile, you are asked first.
- Variables set by scripts last until you close the app. They stay out of your
  files unless you choose Keep in the environment or collection editor.
- After deleting a request or folder, Undo in the message puts it back where it was.
  The message stays for eight seconds.
- Clicking a request opens a preview, which the next click replaces. Editing,
  sending or double-clicking keeps it open.
- File > Run collection, or Run folder in a folder's menu, sends many requests in
  order, optionally once per row of a data file. Results can be exported as JSON
  or JUnit.
- Paste a cURL command into an empty address, or use File > Import cURL. The Code
  pane shows the request as cURL, JavaScript or Python while you edit it, with
  variables filled in, including passwords and tokens.
- Requests outside a collection stay in their tab until you save them, which adds
  them to a collection. With several open, the line above the address says which.
- Click the environment at the bottom left to switch. It turns red when its name
  looks like production.
- Typing `{{` lists the variables you can use, with their values. Enter, Tab or a
  click fills one in; Esc closes the list.
- JSON and XML bodies are indented, closed and checked as you type, and names used
  elsewhere in the body are suggested. Format indents all of it; variables may
  stand anywhere.
- Scripts are completed as you type: what `pm` and the assertions have, the names
  of variables, requests and libraries, the fields of the last response, and
  snippets such as `test status`. Point at a word to read what it is for. Syntax
  errors are marked before you send.
- JSON responses can be folded and shown as a table. Hover a line for its path;
  click its text to copy it.
- Cmd+F finds text in a response, in upper or lower case. Enter and Shift+Enter step
  through the matches, unfolding what hides them; Esc closes the search.
- Panes can be hidden and resized, and request and response put side by side. The
  theme, row height and pointer light are under File > Settings.
- The files you had open are reopened at the next start.
- History keeps the last 200 requests you sent, as they were, including any
  credentials typed into them. It is stored unencrypted in a file only your user
  account can read: `~/Library/Application Support/Restman` on macOS,
  `%APPDATA%\Restman` on Windows, `~/.local/share/restman` on Linux.
- OAuth 2.0: Get new token signs in with your browser where needed. The provider
  has to allow a callback URL on this computer, such as
  `http://127.0.0.1:8765/callback`; Postman's own `oauth.pstmn.io` cannot be used.
  Tokens last until you close the app and stay out of your files.
- File > Settings holds the proxy, client certificates, HTTP version and time
  limit. They are stored next to the history, also unencrypted.
- Files named in request bodies are looked up next to the collection file.

| Shortcut (Ctrl on Windows and Linux) | |
| --- | --- |
| Cmd+K, Cmd+P | Search requests and commands |
| Cmd+Enter | Send |
| Cmd+F | Find in the response |
| Cmd+S, Cmd+Shift+S | Save, save as |
| Cmd+N, Cmd+O | New request, open collection |
| Cmd+W | Close tab |
| Cmd+B, Cmd+J, Cmd+I | Show or hide the sidebar, console, code |
| Cmd+\\ | Request and response side by side or stacked |
| Cmd+, | Settings |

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

Requests and test results are compared with Newman's. Known gaps:

- Authentication: OAuth 1.0, Hawk, NTLM, JWT, ASAP and Akamai EdgeGrid are not
  supported, nor is the implicit grant of OAuth 2.0.
- Proxies must be HTTP proxies; the system's proxy settings are not read.
- Certificates and keys must be PEM files, not PFX.
- `/./` and `/../` in paths are collapsed, and only the common `{{$random…}}`
  variables exist.

Newman sends OAuth 2.0 requests without credentials if the collection holds no
access token. Restman requests one first when the grant type is client
credentials or password, and renews it when it expires.

Scripts cannot use `crypto.subtle`, `Intl`, `pm.vault`, `pm.require` packages or
`pm.execution.runRequest`. A script that throws while an asynchronous test is
pending fails the run; Newman 6.2 ignores the error.

To check that your own exports survive a read and write unchanged:

```sh
cargo run -p restman-collection --example round_trip -- *.json
```

Scripts run in Postman's sandbox, licensed under Apache 2.0. The fonts are
Schibsted Grotesk and Commit Mono, under the SIL Open Font License. `restman
licenses` prints the licenses.
