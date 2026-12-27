# Architecture review, 25 December 2026

Reviewed: commit 9b8fac9, about 7,100 lines of Rust. Two reviews were made separately, by Claude
(Opus) and by Fable, and then compared. The program was called BIBI then; it is BBCode now.

**Update, 26 December:** the whole plan is done. A second, independent review (by Codex) then
showed that four of the 17 fixes (6, 10, 15 and 16) had gaps, and found 15 more faults, the worst
being that typing could start a project's own Python. Those were fixed, and a second round by both
reviewers on 27 December found gaps in some of the fixes. What they could reproduce is fixed too,
except what the README lists under "Good to know". The tests under "found by an independent review"
and "found by the second round of reviews" in `src/app/tests.rs` hold this down. File and line
references are to the reviewed commit, so they no longer match.

How sure each point is: **[test]** a failing test shows it; **[code]** read in the code only.
Tests by either reviewer were run by Claude on a copy of the commit.

## Verdict

The foundations are good: text buffer, saving, program runner, debugger client, one message queue.
The weak spot is one design gap, and it causes most of the serious faults:

> Late events (a definition found, a debugger stop, a finished download) can change the active file
> or cursor while a popup, dialog or list still assumes the old one.

At the time, nothing in the code said which file a pending action belonged to.

## Faults found

### Can lose work

1. **"Discard" can hit the wrong file.** [test] A and B both have unsaved changes. In A press Ctrl+D,
   then Alt+F3. The dialog asks about A; the definition opens B; Discard closes B and its edits
   are gone. The dialog does not record its file (`app/dialogs.rs:25`, `app/files.rs:40`).
2. **Exit can skip a file.** [test] Ctrl+Q, discard A, save B, and saving B fails, so BIBI stays open.
   Keep working in A, press Ctrl+Q again: A is not mentioned and its new edits are lost. The list
   of discarded files outlives the exit attempt (`app/files.rs:15`, `app/dialogs.rs:112`).
3. **Accepting a suggestion can delete lines.** [test] The cursor jumps within the file while the popup
   is open; Tab then replaces everything in between. Undo brings it back (`app/assist.rs:179`).

### Crashes (unsaved work goes to recovery files)

4. **Popup open while another, shorter file appears.** [test] `app/assist.rs:195`.
5. **Open-files list open while the order changes.** [test] `app/files.rs:87`. The list holds positions,
   not files, so it can also open the wrong one.

### Wrong behaviour

6. The debugger download continues with whichever file is active when it ends. [test] `app/mod.rs:353`
7. Typing after Ctrl+D can silently cancel the search for the definition. [test] `services/process.rs:29`
8. A service that never answers blocks its queue for good; there is no time limit. [test] `services/process.rs:105`
9. Closing a hung service can start a new process that nobody owns. [test] `services/process.rs:85`
10. A late definition switches files while you type. [test] `app/assist.rs:126`
11. "No definition found" or "needs Smart Python" depends on which service answers first. [test] `app/assist.rs:136`
12. `#` inside a service command cuts the command off. [test] `settings.rs:16`
13. If a program prints without pause after a debugger stop, BIBI keeps showing it as stopped there.
    [test] The deadline is only checked when the queue is empty (`main.rs:182`). Fable did not
    reproduce this; here it failed 5 times out of 5.
14. A menu and a dialog can be open together. [test]
15. A breakpoint stop moves the focus to the editor, so input meant for the program can land in the
    source. [code] `app/debug.rs:179`
16. Three service crashes in one session disable it until restart. [code] `services/process.rs:33`
17. Completion uses the Python of the opened folder, but running uses the one nearest the script.
    They can differ. [code] `app/assist.rs:49`, `run/runner.rs:103`

## Structure

**Dependencies.** `editor/` is clean: it knows nothing about messages or the terminal. Two cycles
exist. `services`, `packages`, `project` and `run` need `Msg` from `main.rs`, which needs them; and
`app` and `ui` need each other, because themes live in `ui`. Both are cheap to undo: give `Msg` its
own file and move `theme.rs` out of `ui/`.

**Deep modules** (much behaviour, small interface): Buffer, Document, Runner, Debugger, Highlighter,
Picker. Keep them as they are.

**`App` is one module in nine files.** It has 42 fields and 97 methods, and every method can touch
every field. All eight behaviour files use the active document directly. The earlier split helps
reading, but it does not protect anything. Two modules are missing:

- *Workspace*: open files, which is active, what may be lost, breakpoints of closed files.
- *Session*: runner, debugger, run number, waiting deadline, last error. Today these are separate
  fields with unwritten rules between them.

**Overlays.** Menu, dialog and picker are three separate options, so eight combinations are possible
and few are valid. The order of precedence is repeated in several functions.

**Services** is a real seam, with two different implementations. Its contract leaves out that answers
may be late, replaced or never come.

## Measurements

| Measure | Result | Reading |
|---|---|---|
| Tests | 62 pass in about 7 s | Real Python, terminal and debugger, driven by keys. Very good style. |
| Largest file without tests | `buffer.rs`, 586 lines | Fine: one job. |
| Complexity (clippy, cognitive) | mouse 50, key 25, run 23, submit 17 | `mouse` and `key` mix duties. `run` is a flat list; leave it. |
| Random planted faults | 16 of 26 caught | Of the 10 missed, 4 do not matter, 5 are test gaps, 1 is unclear. |
| Faults planted in late-answer checks (Fable) | 2 of 15 caught | The weak spot. |
| Coverage | not measured | Needs a tool that is not installed. |

The planted faults are small samples made with a script, not a full run of a mutation tool.
The debugger and jedi tests reported "ok" when those were missing, although they were skipped.

## What to take from the three sources

**Uncle Bob's post and pipeline**
([post](https://x.com/unclebobmartin/status/2044114698451476492),
[article](https://medium.com/@adrianbailador/uncle-bobs-agent-pipeline-from-informal-specs-to-mutation-tested-net-code-ac2baa45cfd5),
[role prompts](https://github.com/unclebob/swarm-forge/tree/six-pack))

- Adopt: mutation testing now and then on the risky files; property tests, especially random orders
  of keys and late events; one small automatic check on dependencies.
- Adopt in a light form: agree behaviour first. Before a feature, write a few lines on what should
  happen, including "and if the answer comes late?".
- Skip: complexity limits as a gate (6 in the article, CRAP 10 in the prompts). None of the faults
  above is a complexity problem.
- Skip: Gherkin and a six-agent pipeline. The key-driven tests already work as acceptance tests, and
  parallel agents are too much for one person and one older laptop.
- Disagree: judging agent code by measurements alone. Faults 1 and 2 passed a green test suite. They
  were found by asking what happens when events cross.

**Matt Pocock's skills** ([engineering](https://github.com/mattpocock/skills/tree/main/skills/engineering))

- Adopt: the deletion test, "two adapters make a real seam", and testing through the interface.
- Adopt: a one-page glossary (document, workspace, session, run, request, service).
- Skip: asking for agreement on every test seam, issue-tracker flows, more than one or two decision
  records.

## Plan, in order

| | Change | Fixes | Risk | Strength |
|---|---|---|---|---|
| 1, done | Tie every pending thing to its file: dialogs, lists, popup, download, definition. Turn the failing tests into permanent ones first. | 1-6, 10, 11, 14 | Low | Strong |
| 2, done | Repair the service process: time limit, clean shutdown, newest job per kind of request, restart count. Also the `#` and deadline faults. | 7-9, 12, 13, 16 | Low | Strong |
| 3, done | Extract Workspace, with one place that switches files. | Keeps 1-6 fixed by design | Medium: touches most of `app/` | Strong |
| 4, done | One Overlay type, and a Session module. Split `mouse` and `key` along the way. | 14, 15, 17 | Medium | Worth exploring |
| 5, done | Random-order event tests; move `Msg` and themes; make skipped tests visible; glossary. | Prevents a return | Low | Worth exploring |

Fable put Workspace second. Claude puts the service repair before it, because it is small and separate.

**Leave alone:** the single message queue, the text buffer, the save path, the debugger's
message-in, effects-out design, the command table, the theme roles, the service protocol, and tests
with real processes.
