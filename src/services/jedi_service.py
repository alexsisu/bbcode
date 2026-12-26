# Answers bbcode's requests with jedi. Reads and writes one JSON object per line.
# It runs under the user's own Python. The project's environment is only read: jedi loads
# no compiled modules from it, and its Python is never started.
import glob
import json
import sys

out, sys.stdout = sys.stdout, sys.stderr  # nothing else may print on the answer channel
sys.path[:0] = sys.argv[1:]
try:
    import jedi
except Exception:
    jedi = None


def answer(q):
    if jedi is None:
        return {"error": "it needs Options > Smart Python"}
    libs = glob.glob(glob.escape(q["venv"]) + "/lib/python3*/site-packages") if q["venv"] else []
    project = jedi.Project(q["root"], added_sys_path=libs, load_unsafe_extensions=False)
    script = jedi.Script(q["text"], path=q["path"], project=project)
    at = q["line"], q["column"]
    if q["method"] == "complete":
        found = script.complete(*at)
        found.sort(key=lambda c: c.name.startswith("_"))
        return {"items": [{"label": c.name, "kind": c.type} for c in found[:500]]}
    if q["method"] == "definition":
        for d in script.goto(*at, follow_imports=True):
            if d.line:
                path = d.module_path or q["path"]
                return {"path": path and str(path), "line": d.line}
    return {}


for line in sys.stdin:
    try:
        reply = answer(json.loads(line))
    except Exception:  # jedi can stumble over half-typed code; that is no reason to stop
        reply = {}
    out.write(json.dumps(reply) + "\n")
    out.flush()
