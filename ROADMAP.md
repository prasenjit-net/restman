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

### 4. Variable suggestions

*Done when* typing `{{` in an address, table, auth field or body lists the
variables available there, with their current values and where they come from.
Values marked secret stay hidden.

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
