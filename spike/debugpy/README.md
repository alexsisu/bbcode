# debugpy spike

Proves that a Rust process can drive debugpy over DAP while the debugged program
runs in a pseudo-terminal we own. Run with:

    python3 -m venv .venv && .venv/bin/pip install debugpy
    cargo run            # all scenarios, or: cargo run steps|stop|crash|foreign
    TRACE=1 cargo run steps   # dump the DAP traffic

## Findings for the IDE

- `launch` is answered only after `configurationDone`. Never block on it: send it,
  wait for `initialized`, set breakpoints, then `configurationDone`.
- With `console: integratedTerminal` the adapter asks us (`runInTerminal`) to spawn
  the program, so it lands in our PTY; `input()` and `isatty()` behave normally.
- The user's interpreter does not need debugpy. The IDE can keep one private copy.
- `sys.exit(nonzero)` stops as an uncaught `SystemExit`; auto-continue it.
- Breakpoints can be changed and the program paused while it is running.
- Startup is about a second, a step a few milliseconds (debug build, Intel Mac).

Not covered yet: threads, child processes, Linux, Python newer than 3.9.
