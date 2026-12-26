# BBCode

A Borland-style terminal IDE for Python, written in Rust.

    cargo install --path .     # once; puts `bbcode` in ~/.cargo/bin

    bbcode .                   # open a folder: starts in the navigator
    bbcode a.py                # open a file; it is created on save if it does not exist
    bbcode                     # the same as `bbcode .`

To work on it: `cargo run -- a.py` and `cargo test`.

## Keys

F1 lists them all, F10 opens the menu. On a Mac you may need fn+F-key.

| Key | Action | Key | Action |
|---|---|---|---|
| F5 | Run / continue | Ctrl+R | Find a file (also Ctrl+Shift+R) |
| F7 / F8 | Step into / over | Ctrl+T | Navigator |
| F9 | Breakpoint (or click the line number) | Ctrl+B | Open files |
| F4 | Run to cursor | Ctrl+F / Ctrl+K | Find / replace |
| Ctrl+F2 | Stop | Ctrl+D or F12 | Go to definition |
| Ctrl+W | Add watch | Tab / Ctrl+Space | Accept / ask for a suggestion |

## Behaviour worth knowing

- F5 saves all open files that have a name. With breakpoints set, it runs under the debugger.
- Programs start in the script's folder, with the nearest `.venv` or `venv` above it, then
  `$VIRTUAL_ENV`, then `python3` on PATH.
- While a program runs with the output pane focused, it gets every key except F-keys, Alt+menu
  letters and Ctrl+Q. Ctrl+C interrupts it.
- debugpy (debugging) and jedi (Options > Smart Python) are downloaded only after asking, to
  `~/.local/share/bbcode`. Projects are never changed.
- If the IDE is killed or crashes, unsaved work goes to `<file>.recovered1` beside the original.
- Settings are in `~/.config/bbcode/config.toml`. Adding tools of your own: `docs/extending.md`.

## Code

    src/app/       state and behaviour, by topic (input, files, session, debug, assist...)
    src/editor/    text buffer, file loading and saving, syntax colours
    src/run/       running programs in a pseudo-terminal, debugpy client
    src/services/  completion and other code knowledge, the extension point
    src/ui/        drawing and themes; reads the app, never changes it
    form, picker   reusable dialog widgets

- Everything that happens reaches the UI thread as a `Msg` on one bounded channel.
- All text changes go through `Buffer::splice`, which also moves breakpoints.
- vt100 loses rows when it shrinks, so `Runner` replays its raw log (last 1-2 MB) on resize.
- The debugger tests need `spike/debugpy/.venv` (see its README) and are skipped without it.

## Themes

Options > Theme. Colours come from, with thanks: Turbo Pascal Modern (ionis), Spaceduck
(pineapplegiant), Night Owl(ish) (Sarah Drasner, batpigandme), Woolly Pro (DiamondBar9), Helsing
(Caffeinated Minds) and Solarized (Ethan Schoonover).

## Ideas for later

Problems shown while typing (ruff), select and copy in the output pane, conditional breakpoints,
Homebrew package.
