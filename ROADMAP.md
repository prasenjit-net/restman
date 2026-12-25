# Roadmap

Features planned for Restman, in the order they are meant to be built. See
[PLAN.md](PLAN.md) for how the app got here and what is not planned.

## Next

### 1. Several collections open at once

Opening a collection currently replaces the open one.

*Done when* the sidebar lists every open collection, each can be saved and closed
on its own, requests use their own collection's variables, and all of them are
reopened at the next start.

### 2. Undo for delete

Deleting a request or folder cannot be undone.

*Done when* the message shown after deleting has an Undo button that puts the
item back where it was, with everything in it.

### 3. Search in responses

*Done when* Cmd+F (Ctrl+F on Windows and Linux) finds text in a response body,
shows the number of matches, steps through them, and unfolds JSON that hides one.

### 5. A better body editor

The JSON and XML editor is close to plain text: new lines start at the left
edge, brackets have to be closed by hand, only JSON can be formatted, and XML has
no colors.

*Done when*, in JSON and XML bodies:

- Enter keeps the indentation and adds a level after an opening bracket or tag;
  Tab and Shift+Tab indent and unindent the selected lines.
- Typing an opening bracket, quote or XML tag adds the closing one, typing over
  the closing one skips it, and Backspace removes an empty pair. Typing `{{` for
  a variable still works.
- The bracket or tag that matches the one at the cursor is highlighted.
- Property names, tags and attributes already used in the body are suggested, as
  are `true`, `false` and `null` in JSON.
- XML has colors and can be formatted like JSON, and a mistake in either is
  marked on its line. Variables such as `{{id}}` do not count as mistakes.
- Each of these changes can be undone in one step.

GraphQL queries and scripts get the indentation and brackets too.

## Later

### 5. Saved example responses

Examples in a collection are kept in its file, but the app does not show them.

*Done when* a request's examples can be viewed, renamed and deleted, and a
response can be saved as a new one.

### 6. Cookie manager

Cookies are stored and sent, but cannot be changed.

*Done when* cookies can be listed by domain, added, edited, deleted and cleared.

### 7. More imports

*Done when* OpenAPI 3 files and Postman v2.0 collections can be imported as new
v2.1 collections, and anything that could not be carried over is listed.

### 8. Secrets in the system keychain

History and the proxy and certificate settings are stored unencrypted, in files
only the user's account can read.

*Done when* proxy passwords and certificate passphrases are kept in the macOS
Keychain, Windows Credential Manager or Linux Secret Service, existing ones are
moved there, and credentials in the history are no longer stored in plain text.
Where no keychain is available, the app says so.
