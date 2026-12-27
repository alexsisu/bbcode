# Contributing

Thank you for looking in. Reports from other computers are as welcome as code.

## Try it on your system

1. Install it: `cargo install --git https://github.com/alexsisu/bbcode`
2. Make a folder with a small `a.py` that has a function, an `input()` and a loop. Run `bbcode .`
3. Go through this list and note what looks or feels wrong:

   - [ ] The frames, menu (F10) and colours look right. Try two themes.
   - [ ] F-keys arrive. Also Shift+F5, Shift+F8, Ctrl+F2, Alt+F3, Ctrl+Space.
   - [ ] F5 runs the file, and you can answer its `input()`.
   - [ ] F9 sets a breakpoint, Shift+F5 stops there, F8 steps, variables show.
   - [ ] Ctrl+C, Ctrl+V and the mouse work.
   - [ ] Typing a few letters brings suggestions.
   - [ ] After Ctrl+Q the terminal is as it was before.

4. [Open a platform report](https://github.com/alexsisu/bbcode/issues/new?template=platform-report.md).
   "Everything works" is a useful report too.

## Work on the code

```sh
git clone https://github.com/alexsisu/bbcode && cd bbcode
cd spike/debugpy && python3 -m venv .venv && .venv/bin/pip install debugpy && cd ../..
pip install jedi           # for the python3 on your PATH
cargo test
cargo run -- some.py
```

The tests drive the real program with keys, a real Python and a real debugger. If debugpy or jedi is
missing they fail and say so; `BBCODE_ALLOW_SKIP=1 cargo test` goes without.

### Where things are

    src/workspace.rs   the open files; the only place that switches between them
    src/app/           what the IDE does, by topic (input, overlay, files, session, debug, assist...)
    src/editor/        text buffer, loading and saving, syntax colours
    src/run/           a run: the program's terminal, the debugger, the session around them
    src/services/      completion and other knowledge about code; the extension point
    src/ui/            drawing; reads the app and never changes it
    src/msg.rs         everything other threads can tell the UI thread

[docs/glossary.md](docs/glossary.md) explains the words, and
[docs/architecture-review.md](docs/architecture-review.md) how it came to look like this.

### House rules

- **Ask "and if the answer comes late?"** Anything that waits must remember which file it is about,
  and must not switch files while a dialog is open. `nothing_is_lost_in_any_order` tests that with
  random keys and events; `BBCODE_SEEDS=200 cargo test nothing_is_lost` tries harder.
- Test through keys and the screen where you can, as `src/app/tests.rs` does.
- Text changes go through `Buffer::splice`, which also moves the breakpoints.
- Nothing is downloaded, and no project is touched, without asking the user.
- The code is laid out by hand; please do not run `cargo fmt` over it.

By contributing you agree that your work is released under the [MIT license](LICENSE).
