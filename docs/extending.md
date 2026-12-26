# Extending BBCode

Completion and go-to-definition come from *services*. BBCode asks all of them and merges the answers.

## A service in any language

Add a line to `~/.config/bbcode/config.toml` (in double quotes, write `\"` for a quote); the command is run by `/bin/sh` when first needed:

    service.mine = "python3 /path/to/my_service.py"

It reads one JSON object per line and must write exactly one line in reply to each:

    {"id": 1, "method": "complete", "path": "/p/a.py", "root": "/p", "text": "...", "venv": "/p/.venv", "line": 3, "column": 5}
    {"items": [{"label": "hello", "kind": "snippet"}]}

- `line` counts from 1, `column` from 0, in characters. `path` is null for an unsaved file.
- `venv` is the environment the file would run in, or null. Read it if you like, but do not start
  its Python: requests come while typing, and the user may not trust the project.
- Your service gets the whole text of the file being edited.
- `label` replaces the partial word before the cursor. `kind` is shown beside it.
- `definition` expects `{"path": "/p/b.py", "line": 10}`.
- Reply `{}` to methods you do not know: more may be added.
- Flush after each line. While you are busy, only the newest request of each method waits for you.
- Answer within 20 seconds, or the process is stopped and started again for the next request.
  After three failures in a row BBCode leaves it alone for a minute before the next try.
- To say that you cannot work, reply `{"error": "why"}`.

A complete example:

    import json, sys
    for line in sys.stdin:
        q = json.loads(line)
        items = [{"label": "hello_world", "kind": "mine"}] if q["method"] == "complete" else []
        print(json.dumps({"items": items}), flush=True)

## A new capability

In `src/services/mod.rs`, add a variant to `Request` (say `Hover`) and to `Answer`, send it with
`App::ask`, and handle the answer in `App::answer` (`src/app/assist.rs`). Built-in services
implement the `Service` trait; `words.rs` is the smallest example. Answers arrive late: check that the
user is still in the same place, as `App::located` does, before changing what is on screen.
