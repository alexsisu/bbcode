# BIBI

A Borland-style terminal IDE for Python, written in Rust.

    cargo run -- file.py     # Ctrl+Q or File > Exit to leave
    cargo test

Keys: F1 lists them, F10 opens the menu. On a Mac you may need fn+F-key.

## Status

- [x] debugpy spike (`spike/debugpy`, findings in its README)
- [x] 1. Shell: menus, panes, mouse, theme, terminal restore
- [ ] 2. Editor: open/save, selection, clipboard, undo, search, highlighting
- [ ] 3. Run: interactive output, stop, `.venv` detection, traceback jump
- [ ] 4. Debug: breakpoints, stepping, variables, call stack, watches
- [ ] 5. Polish: multiple files, ruff, config, Homebrew
