# Load testing plan

Run a collection as many users at once with `restman load`, and start, watch and
review such tests in the app's Load tab. See *Stages* for what is built.

## Goal

```sh
restman load api.json --users 50 --ramp-up 30s --duration 5m --report result.json
restman load --config load.yaml
restman load --config load.yaml --users 200   # switches override the file
```

- Every setting is a switch, and the same settings can come from a YAML file.
- The command does the whole test. The app only starts it as a separate process,
  follows it, and shows the report it writes.
- Several tests can run at once, and the app keeps track of all of them.
- Any collection that works with `restman run` works here unchanged, scripts
  included.
- Response times are HTTP only. Time spent in scripts never counts.
- Memory use does not grow with the length of the test.

Not in scope: several machines acting together, and replacing k6 for very large
tests.

## Rules

### What passes and what fails

| What happened | Counted as |
| --- | --- |
| A response, whatever its status | Passed |
| A test in a post-response script failed | Failed |
| A post-response script stopped with an error | Failed |
| No response: refused, timed out, TLS or name lookup failed | Failed, with or without a script |
| A pre-request script stopped with an error | A warning; the request is still sent |
| The request was skipped by its script | Not counted |

- A request fails once, however many of its tests fail.
- Status codes are always shown, so 503s are visible even if no test looks at
  them.
- Without a response the scripts still run, as in `restman run`, but the request
  is failed already. The reasons are listed with their counts.

**The whole test** passes if no request failed. Limits replace that rule, since a
few failures under load are often acceptable: `--fail-if "failed>1%"`. Limits of
`--abort-if` have to be kept as well, but do not lift the rule: they only say
when to give up.

### What is measured

**Response time** is from the start of sending a request to the last byte of its
response. It leaves out:

- scripts, preparing the request, and waiting for a free script engine;
- opening the connection (name lookup, connect, TLS), which is reported in its
  own column. Most requests reuse a connection and have none.

Redirects and a Digest challenge belong to their request; their HTTP times are
added up. This is the same definition as `http_req_duration` in k6, so results
can be compared.

Requests made by scripts with `pm.sendRequest`, and requests for OAuth tokens,
stay out of the totals. The former get a row of their own.

Scripts can still lower the number of *requests per second*, because a user
sends the next request only after the scripts have ended. The report therefore
shows script time separately, and warns if scripts held the test back.

### What an iteration keeps

An iteration is one pass through the collection by one user. All its scripts
run, and they see each other's changes: a token saved by "Log in" is there for
"List orders". When the iteration ends, everything is thrown away.

| | Within an iteration | Next iteration | Other users |
| --- | --- | --- | --- |
| Variables of every scope | kept | reset | never shared |
| Cookies | kept | reset | never shared |
| Undeclared script globals | kept | reset | never shared |
| Connections | kept | kept | never shared |
| OAuth tokens fetched by Restman | kept | kept | shared |

Nothing is written back to the environment or collection file.

**This has one consequence.** Many collections log in once and reuse the token
until it expires. With a full reset they log in on every iteration, which puts
more load on the login endpoint than real users do. Two options cover this:

- `--setup "Log in"` runs a folder or request once before the test. What it
  leaves behind is the starting point of *every* iteration. It is not measured,
  and the test does not start if it fails. All users then share one account.
- `--keep user` lets each user keep variables and cookies from one iteration to
  the next, so each logs in once. Users still never see each other's.

The default is `--keep iteration`.

## Command line

### Options

Shared with `restman run`, with the same names: collection, `-e`, `-g`,
`--env-var`, `--global-var`, `--folder`, `-d`, `--delay-request`,
`--timeout-request`, `--timeout-script`, the TLS and proxy options,
`--http-version`, `--ignore-redirects`, `--working-dir`.

| Option | Default | Meaning |
| --- | --- | --- |
| **Load** | | |
| `-u, --users N` | 10 | Users at once, 1 to 1,000; with `--rate` the most there may be, 100 by default |
| `--duration TIME` | 30s | The whole test, ramps included: `45s`, `5m`, `1h30m` |
| `-n, --iteration-count N` | | Total for all users together |
| `--iterations-per-user N` | | Each user stops after this many |
| `--ramp-up TIME` | 0s | Time until all users have started |
| `--ramp-down TIME` | 0s | Time in which users leave at the end |
| `--stage TIME:USERS` | | Repeatable, such as `--stage 1m:50 --stage 5m:50 --stage 30s:0`; replaces users, duration and ramps |
| `--rate RATE` | | Iterations to start, such as `200/s` or `90/m`, up to 1,000 a second; the ramps then change the rate. Not with stages, `--iterations-per-user` or `--delay-iteration` |
| `--delay-iteration TIME` | 0s | Pause of a user between iterations; `1s-5s` picks a random one |
| `--grace TIME` | 10s | Time for requests under way at the end |
| **State** | | |
| `--setup NAME` | | Folder or request to run once before |
| `--keep iteration\|user` | iteration | See above |
| `--data-order sequential\|random` | sequential | Rows are reused once all were handed out |
| `--no-connection-reuse` | off | A new connection for each request |
| **Result** | | |
| `--fail-if LIMIT` | | Repeatable; see below |
| `--abort-if LIMIT` | | Repeatable; the same, and ends the test early |
| `--report FILE` | | Write the result as JSON |
| `--html FILE` | | Write the result as a web page |
| `--percentiles LIST` | 50,90,95,99 | Which ones to report |
| `--failure-details` | off | Put bodies of failed responses in the report |
| `--progress auto\|lines\|json\|none` | auto | How to report while running |
| **Other** | | |
| `-c, --config FILE` | | YAML file with any of these |
| `--dry-run` | off | Check everything, print the settings, send nothing |
| `--script-engines N` | one per script thread | More, for slow `pm.sendRequest` |

If several ends are given, the first one reached counts. Giving a number of
iterations without `--duration` removes the 30 s default. `--timeout-request`
defaults to 30 s here; `run` has no limit.

### Configuration file

Keys are the long names of the switches, so there is one set of names to learn.

```yaml
collection: shop.postman_collection.json
environment: staging.postman_environment.json
env-var:
  api_key: ${SHOP_API_KEY}

setup: Log in
stage:
  - 1m: 50
  - 5m: 50
  - 30s: 0
iteration-data: customers.csv
delay-iteration: 1s-5s

fail-if:
  - p95>500ms
  - failed>1%
  - p99[List orders]>2s
report: result.json
```

- Defaults are overridden by the file, and the file by switches. A list on the
  command line replaces the file's list; `--env-var` and `--global-var` are
  merged by name.
- Paths are relative to the file.
- `${NAME}` is read from the environment variables of the process, so that the
  file can be committed without secrets. A missing one is an error.
- Unknown keys are errors with a line number, and a suggestion for misspelled
  ones.
- `serde-saphyr` reads the file. The better known `serde_yaml` is deprecated.

### Limits

`METRIC [REQUEST] OPERATOR VALUE`, such as `p95>500ms` or `failed[Log in]>0`.

- Metrics: `avg`, `max`, `p50` and other percentiles, `failed`, `no-response`,
  `rate` (requests per second). `failed` and `no-response`, which is the part of
  `failed` without an answer, take a number or a percentage.
- A misspelled metric or an unknown request stops the command before anything is
  sent.
- A response time limit is broken if there was no response at all.
- `--abort-if` is checked every second, over the whole test so far. Once a limit
  was broken five times in a row, the test ends like after Ctrl-C, but has
  failed. The first requests may be slow without ending it.

### A fixed rate

With a fixed number of users, a slow server also slows down the users, which
hides part of the problem. `--rate` starts iterations on time instead, whether
earlier ones are done or not.

- Users wait for their turn. A new iteration goes to one who has nothing to do,
  so only as many are busy as the rate needs.
- If all are busy, iterations start late. They are counted, with the longest
  delay, and lead to a warning: *The rate was not kept with at most 100 users:
  310 of 6,000 iterations started late, by 1.2 s at most.* Response times stay
  what they are, HTTP only, and do not include the delay.
- Iterations that could not start before the end are reported as missing.
- The rate counts iterations, not requests: a collection of five requests at
  `20/s` sends 100 requests a second.

### Exit codes and stopping

| Code | Meaning |
| --- | --- |
| 0 | Passed |
| 1 | Failed, or a limit was broken |
| 2 | Could not start, or the setup failed |

Ctrl-C ends the test early: requests under way get their grace period, and the
report is still written, marked as stopped. A second Ctrl-C quits at once.

### Output

```text
Shop API · up to 50 users for 6 m 30 s · staging.example.com

 2:14  50 users   412 req/s   p50 88 ms   p95 240 ms   0.3% failed

Request         Count  Failed     p50     p95     p99     max
Log in          6,120    0.0%   92 ms  210 ms  380 ms   1.2 s
List orders    24,480    0.4%   84 ms  251 ms  610 ms   3.0 s
Total          30,600    0.3%   86 ms  243 ms  570 ms   3.0 s

Status codes   200 × 30,502   503 × 98

Failures
  98 × List orders · status is 200: expected 503 to equal 200

Limits
  ok  p95>500ms   243 ms
  ok  failed>1%   0.3%
```

The live line is rewritten in a terminal; elsewhere a line is printed every
10 s.

## Report

One JSON file, used by the app, CI and other tools. It has a `version`, and the
app refuses versions it does not know.

- Settings, start, duration, host names, whether it was stopped, the verdict.
- Totals, and the same for each request: counts, status codes, reasons for
  missing responses, bytes, response times, connection times.
- Tests by name with how often each passed and failed, at most 100 names per
  request.
- A timeline: users, requests per second, failures, p50 and p95 for each second.
  Long tests merge seconds to stay under 3,600 rows.
- Limits with the measured values, and warnings.
- The first 20 failures of each request: test, message, status, address without
  its query. Bodies only with `--failure-details`. Headers and variable values
  never, because they may hold credentials.

It is written to a temporary file and renamed, so a report is complete or absent.

`--html`, and *Export HTML…* in the app, make a page of the same content to send
to others. It is a single file without scripts or anything from elsewhere, in the
app's colors, light or dark as the reader prefers.

## The app and the command

```text
Restman app                                  restman load (one per test)
  Load tab                                     engine: users, scripts, HTTP
    start ── settings, one line of JSON ──▶ stdin
    stop  ── "stop" ──────────────────────▶ stdin
    live view ◀── one line of JSON a second ── stdout
    if it breaks ◀── error text ───────────── stderr
    report ◀───────── its last line ────────── also saved as a file
```

**The app never calls the load engine.** A test cannot slow down or crash the
window, and each test has its own memory and script engines.

- **Starting:** the app runs its own executable (`current_exe`) with
  `load --controlled`, a hidden switch: read the settings and commands from
  stdin, and write messages to stdout. The file for the report is one of the
  settings.
- **Settings through stdin**, not switches or temporary files. Other programs
  can see the switches of a process, and these settings can contain tokens and
  passwords. The line holds the collection itself, with unsaved changes and
  values set by scripts, and the cookies and tokens the app has.
- **Messages:** `started` with what is known of the report, `progress` every
  second, `finished` with the whole report, or `error`. The report has the
  version.
- **Stopping:** `stop` works on all systems. Windows has no equivalent of
  Ctrl-C for a process without a console. If the process has not ended 5 s after
  the grace period, *Force stop* appears and kills it.
- **No leftovers:** if the app crashes, stdin closes, and the command treats that
  as `stop`. A forgotten test cannot keep running against a server.
- **Closing the app** with tests running asks first: "2 load tests are running.
  Stop them and quit?" The commands still write their reports, which are there
  at the next start.
- **Ending without a report:** the tab shows the exit code and the end of
  stderr.
- On Windows the process is started without a console window.

### Load tab

A tab of its own beside Runner, opened from the side bar or with *Load test…* on
a collection or folder.

```text
┌ Load ──────────────────────────────────────────────────────────────┐
│ + New test     │ Shop API · staging.example.com          [ Stop ]  │
│                │ 2:14 of 6:30                                      │
│ RUNNING        │ ┌ Users ┐ ┌ Req/s ┐ ┌ p95 ───┐ ┌ Failed ┐         │
│ ● Shop API     │ │  50   │ │  412  │ │ 240 ms │ │  0.3%  │         │
│   50 users     │ └───────┘ └───────┘ └────────┘ └────────┘         │
│ ● Search       │ Requests per second and users                     │
│   10 users     │ ▁▂▄▆███████████████                               │
│                │ Response time, p50 and p95                        │
│ FINISHED       │ ▁▁▂▂▂▃▂▂▂▂▃▂▂▂▂▂▂▂                               │
│ ✓ Shop API     │ Request        Count   Failed   p50   p95   p99   │
│   today 10:12  │ Log in           820     0.0%    92   210   380   │
│ ✗ Shop API     │ List orders    3,280     0.4%    84   251   610   │
│   yesterday    │                                                   │
└────────────────┴───────────────────────────────────────────────────┘
```

- **New test:** collection or folder, environment, users, duration or
  iterations, ramps or stages, data file, setup, limits. The rest is under
  *Advanced*. *Open YAML…*, *Save as YAML…* and *Copy command* move settings
  between the app and CI. Values from the environment are never written to the
  YAML; a comment names what has to be supplied.
- **Confirmation** before the first test against each host per session, except
  this computer: "Send requests as 50 users to staging.example.com for 6
  minutes?"
- **Report:** verdict, tiles, limits, warnings, both charts, a sortable table of
  requests, and sections for tests, failures and status codes. *Run again*,
  *Export HTML…*, *Export JSON…*, *Delete*.
- **Compare** puts an earlier report next to the one shown, at first the one
  before it of the same collection: what the key numbers were, how much each
  request changed, the earlier p95 in the chart, and settings that differ.
  Changes of 5% and more are colored; smaller ones happen by chance.
- **Look:** the tab is made from what the app has already: its colors, type,
  spacing, row heights, section headings and buttons, in light and dark. Nothing
  is only shown by color, numbers line up in columns, and charts have axes, units
  and values under the pointer.
- **Open report…** shows a report written by the command line, for example in
  CI.
- **Finished tests stay** in the list after a restart, the latest 100 of them.
  Reports are stored next to the history, readable only by the user's account. The app asks for failure
  details, as it is where people look into failures.
- Starting a second test while one runs shows a note: tests on one computer
  share its CPU and network, and can distort each other's results.

## Engine

### Threads

```text
script threads (one per core, less one)       network threads (tokio)
  each owns some users and one script engine    send requests, measure time
  user: prepare → scripts → hand over ───────▶  connect, send, receive
        tests ◀──────────────── response ─────  time already recorded
        update this thread's statistics
                    │ once a second
                    ▼
             collector → progress and report
```

A script blocks its thread for milliseconds. Timing responses on that thread
would add script time to them, so requests are sent and timed elsewhere.

- **Users** are tasks on a script thread's `LocalSet`, because the sandbox
  cannot move between threads.
- **Network:** `Client` optionally holds a tokio `Handle`. If set, `send` moves
  its work there. OAuth, Digest and `pm.sendRequest` all go through
  `Client::send` and need no changes. A compile check confirmed that this future
  can move between threads.
- **Script engines** are shared, because each takes 30 to 45 MB and 125 ms to
  start. A user stays with one engine. Undeclared globals are swapped with the
  user's own around each script, and dropped when the iteration ends.
- **State:** each iteration starts from a copy of the initial variables and
  cookies. `CookieJar` needs a real copy; cloning it shares the jar.
- **Tokens:** `ensure_token` lets one user at a time fetch a token for the same
  credentials. Today 50 users starting together would all fetch.
- **TLS settings** are shared, since loading the system's certificates is slow.
- **Files:** macOS gives apps opened from Finder a limit of 256 open files,
  enough for about 200 users. The command raises its own limit where allowed,
  and otherwise names the limit that was reached.
- **Statistics:** each thread records without locks and hands over its numbers
  once a second. `hdrhistogram`, without its default features, keeps response
  times within 1% of the true value.
- If users wait for script engines for more than 10% of the test, the report
  warns: *Scripts used all the CPU. The server may handle more than this.*

### Code

| Path | Role |
| --- | --- |
| `crates/engine/src/load.rs`, `load_stats.rs` | Users, iterations, stages, statistics |
| `crates/engine/src/runner.rs` | One iteration, split out of `run` and used by both |
| `src/load/config.rs` | Settings: switches, YAML and the app's line, one type |
| `src/load.rs`, `src/load/console.rs` | `restman load`: the test, the verdict, what it prints |
| `src/load/control.rs` | What the app and the command tell each other |
| `src/load/limit.rs` | Limits |
| `src/load/report.rs` | The report, written by the command and read by the app |
| `src/load/summary.rs`, `compare.rs`, `figures.rs` | Key numbers, changes and chart arithmetic, for the app and the page |
| `src/load/html.rs`, `page.css` | The report as a web page |
| `src/load/process.rs` | The app's side: start, follow, stop |
| `src/ui/load.rs` | The Load tab; charts are painted directly |

## Baseline

Measured with version 0.1.2 on a 10-core Mac against a local server:

| Measurement | Result | Consequence |
| --- | --- | --- |
| 100 requests, server takes 50 ms | 5.2 s | Users must run at the same time |
| 3,000 requests without scripts | 0.46 s | Sending is not the bottleneck |
| 300 requests with a one-line test | 1.2 s | A script costs about 4 ms of CPU, so one core runs about 250 a second |
| Connections for about 3,400 requests | about 3,400 | Connections are never reused |

## Stages

One pull request each, usable by itself.

### 1. Reuse connections — done

Normal runs profit too: they skip repeated handshakes.

- `Client` keeps idle connections by scheme, host, port, certificate checks,
  HTTP version, client certificate and proxy.
- They are dropped after 4 s, since many servers close at 5 s, and when either
  side sent `Connection: close`. A connection is kept only if its response was
  read completely.
- A server may close a connection just as it is used. The request is repeated on
  a new one if it never left, or if no answer began and its method is
  idempotent. A `POST` that may have arrived is never repeated.
- `Timings` gains `reused` and the HTTP-only time. The app shows "Connection
  reused" instead of three zeros.
- Newman does the same: it keeps one connection per host for a whole run.

**Tests:** connection counts; the server hangs up between requests; timeout
during a body; a `POST` is not repeated; certificates and proxies are not mixed;
HTTP/2; redirects.

**Done when** 1,000 local requests use one connection, all existing tests pass,
and both sample collections give the same results as before.

### 2. `restman load` — done

Everything under *Rules*, *Command line*, *Report* and *Engine*, including
`--controlled`. Swapping undeclared globals was tried first, as the least certain
part, and works.

**Tests**

- Load: users overlap; ramps and stages; each kind of end; grace period; an
  endless `setNextRequest` loop stops.
- Separation: variables, cookies and globals reach neither the next iteration
  nor another user; `--keep user`; `--setup`; one token request for 50 users.
- Rules: a 500 without a test passes; a failing test fails; a script error
  fails; a refused connection fails, with and without a script.
- Times: a script that is busy for 50 ms does not change the response time.
- Settings: every switch has a YAML key; precedence; paths; `${NAME}`; errors.
- Process: Ctrl-C, `stop`, closed stdin, exit codes, no report left half written.

**Done when**, on the machine measured above:

- 100 users against the 50 ms server reach 1,800 of 2,000 possible requests a
  second.
- p50 with a test script is within 5 ms of p50 without one.
- Memory after 10 minutes is within 10% of memory after 1 minute.
- p95 is within 10% of k6 on the same local server.
- A short test with 200 users passes. `make load-tests` runs it with all other
  tests that put load on a server; CI runs none of them.

Measured: 1,873 requests a second, with p50 53 ms and p95 56 ms. k6 found 1,890,
53 ms and 55 ms. With 50 users and scripts, memory stayed around 400 MB.

### 3. Load tab — done

Everything under *The app and the command*.

**Tests:** window tests for the form, confirmation, two tests at once, stopping,
a process that dies, reports after a restart, and opening a report; screenshots
in light and dark. Those that start a load test run with `make load-tests` only.

**Done when** three tests can run at once and be stopped separately, the window
stays responsive meanwhile, and no process is left after the app is killed.

### 4. More control — done

- `--rate`: a fixed rate, however slow the server is.
- `--abort-if`: end a hopeless test early.
- Comparing two reports in the app, and the report as a web page.

**Tests:** the rate is kept with enough users, and missing iterations are
reported with too few; a hopeless test ends after seconds; nothing in a report
can run code in the page; window tests for the form and the comparison.

Measured with 1,000 iterations a second for 8 s and a server that takes 40 ms:
all 8,000 arrived on time, about 1,000 in each second, with p50 40 ms and p95
41 ms. k6 found 40 ms for both. With only 20 users, 488 a second arrived, and
the report warned about it.

## Risks

| Risk | Response |
| --- | --- |
| Swapping undeclared globals does not work reliably | Clear them after every script, and document the difference from `restman run` |
| A reset per iteration surprises users of login-once collections | `--setup` and `--keep user`; the README shows both |
| Reused connections change results of existing runs | Stage 1 is separate and compared with Newman |
| Scripts limit the load | Warn, and show script time |
| The app is updated while a test runs | The running process is unaffected; the app checks the protocol version of new ones |
| Someone overloads a server that is not theirs | Confirmation in the app; the command prints the host first |
