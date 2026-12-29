<div align="center">

# BBCode

**The Borland feeling, for Python, in your terminal.**

F5 runs. Shift+F5 debugs. F8 steps. F10 opens the menu. No setup, no browser, no mouse needed (though it works).

![BBCode paused at a breakpoint, with variables and program output](docs/images/debugger.png)

[Install](#install) · [Keys](#keys) · [Themes](#themes) · [Extend it](docs/extending.md) · [Help test it](#help-wanted-does-it-work-on-your-machine)

</div>

If you learned to program in Turbo Pascal or Turbo C, your fingers already know this editor.
BBCode brings it back for Python: one small Rust program with an editor, a real terminal for your
program's output, and a real debugger.

## What it does

- **Run with F5.** Your program gets a real terminal pane, so `input()`, colours and Ctrl+C work.
- **Debug with Shift+F5, F7, F8 and F9.** Breakpoints, watches, variables, call stack, run to cursor.
- **Land on the error.** After a crash the cursor is on the line that failed.
- **Find any file with Ctrl+P**, by typing a few letters of its name. Or browse with Ctrl+T.
- **Complete as you type**, and jump to definitions with Ctrl+D.
- **Pick up your `.venv`** without being told.
- **Keep your work safe.** A failed save does not cost you the old text, and if BBCode crashes or is
  told to quit, unsaved changes are put in a file of their own.
- **Be extended in any language.** A completion service is any program that reads and writes JSON
  lines. [The whole recipe fits on a page.](docs/extending.md)

## Install

You need [Rust](https://rustup.rs) and Python 3.8 or newer.

```sh
cargo install --git https://github.com/alexsisu/bbcode
```

Then:

```sh
bbcode .        # open this folder
bbcode a.py     # open a file, or start a new one
```

The debugger (debugpy) and smart completion (jedi) are fetched from PyPI the first time you want
them, and only after asking, and are checked against known checksums. They go to
`~/.local/share/bbcode`; your projects are not touched.

## Keys

F1 shows the main ones, the menus the rest. On a Mac you may need fn+F-key.

| Run and debug | | Get around | | Edit | |
|---|---|---|---|---|---|
| **F5** | Run / continue | **Ctrl+P** | Find a file | **Ctrl+S** / **F2** | Save |
| **Shift+F5** | Debug | **Ctrl+T** | Show / hide the files | **Ctrl+F** | Find |
| **F7** / **F8** | Step into / over | **Ctrl+W** | Show / hide the watches | **Ctrl+K** | Replace |
| **F9** | Breakpoint | **Ctrl+B** | Open files | **Enter** / **Tab** | Accept a suggestion |
| **F4** | Run to cursor | **Ctrl+D** | Go to definition | **Ctrl+Space** | Suggest |
| **Ctrl+F2** | Stop | **Ctrl+E** | Go to the error | **Ctrl+Z** / **Ctrl+Y** | Undo / redo |
| **Ctrl+U** | Add a watch | **F6** | Next pane | **Esc** | Close the suggestions |
| | | | | **Ctrl+R** | Reload the file |

<details>
<summary>Good to know</summary>

- F5 and Shift+F5 save every open file that has a name. F5 ignores breakpoints; Shift+F5 stops at
  them or, if there are none, on the first line. While paused, both continue.
- The watches pane opens by itself while debugging, for the variables.
- If you are typing when the program stops, you stay where you are; Ctrl+E goes to the stop.
- Enter starts a new line, even with suggestions shown, on `import` lines, after a word that is
  already known, and after a name you are inventing (after `def`, `class`, `as` or `for`). A new name
  that begins like a known one is completed: press Esc first. Tab always accepts.
- Editing the same file in another program too? Ctrl+R loads its version, and asks first if you have
  unsaved changes here. Running a file or switching to it does the same if you have none.
- In text files and docstrings, suggestions come only when you ask with Ctrl+Space.
- Programs start in the script's folder, with the nearest `.venv` or `venv` above it, then
  `$VIRTUAL_ENV`, then `python3` on the PATH.
- While your program runs in the focused output pane it gets every key except the F-keys,
  Alt+menu letters and Ctrl+Q.
- Opening and editing a folder does not start the Python in it; F4, F5, Shift+F5, F7 and F8 do.
  Suggestions use the first Python on your PATH, so an environment you have activated is trusted,
  and so are the services in your settings.
- A program that ends normally may leave others running that it started, as in a shell. Ctrl+F2
  stops them only while it runs.
- In tmux, Ctrl+B is taken: use File > Open files in the menu, or press it twice. Over SSH,
  paste text from other programs with your terminal's own paste key.
- After a crash, a closed terminal or a plain `kill`, unsaved work is in `<file>.recovered1` beside
  the original. Nothing can be saved after a power cut or `kill -9`.
- Settings are in `~/.config/bbcode/config.toml`.

</details>

## Themes

Eleven of them, under Options > Theme. The default is Jellybeans; "Terminal colors" uses your
terminal's own. Yes, the blue one is there.

![Six of the themes](docs/images/themes.png)

Colours come, with thanks, from Jellybeans (NanoTech), Turbo Pascal Modern (ionis), Spaceduck (pineapplegiant), Night Owl
(Sarah Drasner) and Night Owlish (batpigandme), Woolly Pro (DiamondBar9), Helsing (Caffeinated
Minds) and Solarized (Ethan Schoonover).

## Help wanted: does it work on your machine?

BBCode has been tested on exactly one computer, an older Intel Mac. **The most useful thing you can
do is try it on yours** and [tell us how it went](../../issues/new?template=platform-report.md),
even if all is well. Ten minutes is plenty.

| System | Terminal | Status |
|---|---|---|
| macOS 12, Intel | iTerm2, tmux | Works |
| macOS on Apple silicon | any | **Not tried yet** |
| Linux | GNOME Terminal, Konsole, Alacritty, kitty... | **Not tried yet** |
| Any | Ghostty, WezTerm, over SSH | **Not tried yet** |
| Python 3.10 and newer | | **Not tried yet** |
| Windows, inside WSL | Windows Terminal | **Not tried yet** |
| Windows itself | | Does not build yet; it needs someone who knows ConPTY |

[CONTRIBUTING.md](CONTRIBUTING.md) has a short checklist, and what to know if you want to write code.

## Ideas for later

Problems shown while typing (ruff), selecting and copying in the output pane, conditional
breakpoints, a Homebrew package. Pick one, or bring your own.

## License

[MIT](LICENSE): use it, change it, sell it, build something else out of it. The license asks only
that its notice stays with the code. If BBCode ends up inside something of yours, a mention of the
project with a link here would be a kind courtesy, though it is not a condition.
