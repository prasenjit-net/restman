#!/usr/bin/env python3
"""Unpack Postman's prebuilt script sandbox into crates/sandbox/vendor.

    npm pack postman-sandbox && tar xzf postman-sandbox-*.tgz
    python3 tools/vendor_sandbox.py package

The published file wraps the code in `module.exports=c=>c(null,"...")`; this
stores the code itself, unmodified, next to its license.
"""
import json, pathlib, re, shutil, sys

package = pathlib.Path(sys.argv[1])
out = pathlib.Path(__file__).resolve().parent.parent / "crates/sandbox/vendor"
version = json.loads((package / "package.json").read_text())["version"]
wrapped = (package / ".cache/bootcode.browser.js").read_text(encoding="utf-8")
literal = re.fullmatch(r'module\.exports=c=>c\(null,(".*")\)\s*;?\s*', wrapped, re.S)
if not literal:
    sys.exit("the package layout changed; update this script")
(out / "postman-sandbox.js").write_text(json.loads(literal[1]), encoding="utf-8")
shutil.copy(package / "LICENSE.md", out / "LICENSE.md")
(out / "README.md").write_text(f"""# postman-sandbox {version}

Postman's script sandbox, © Postdot Technologies, Apache License 2.0 (see
LICENSE.md). `postman-sandbox.js` is the unmodified browser bundle from the npm
package, including the libraries scripts can `require()`. Update it with
`tools/vendor_sandbox.py`.
""")
