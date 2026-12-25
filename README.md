# BIBI

A Borland-style terminal IDE for Python, written in Rust.

    cargo run -- file.py     # Ctrl+Q or File > Exit to leave
    cargo test

Keys: F1 lists them, F10 opens the menu. On a Mac you may need fn+F-key.

## Status

- [x] debugpy spike (`spike/debugpy`, findings in its README)
- [x] 1. Shell: menus, panes, mouse, theme, terminal restore
- [x] 2. Editor: open/save, selection, clipboard, undo, search, highlighting
- [x] 3. Run: interactive output, stop, `.venv` detection, traceback jump
- [x] 4. Debug: breakpoints, stepping, variables, call stack, watches
- [ ] 5. Polish: multiple files, ruff, config, Homebrew

## Notes

- All text changes go through `Buffer::splice`, which also moves breakpoints.
- debugpy is downloaded on first use, after asking, to `~/.local/share/bibi`.
- The debugger tests need `spike/debugpy/.venv` (see its README) and are skipped without it.
- While a program runs with the output pane focused, it gets every key except F-keys, Alt+menu
  letters and Ctrl+Q. Ctrl+C interrupts it.
- Programs start in the script's folder, with the nearest `.venv` or `venv` above it, then
  `$VIRTUAL_ENV`, then `python3` on PATH.
- vt100 loses rows when it shrinks, so `Runner` replays its raw log (last 1-2 MB) on resize.
- If the IDE is killed or crashes, unsaved work goes to `<file>.recovered1` beside the original.
