# Native input fixture

This separate AppKit application contains only synthetic test data. It never
reads other apps, requests OS permissions, accesses the network or installs
global input monitors. Its local event monitor observes events delivered to its
own window. It is not part of the production helper bundle.

Build without launching:

```sh
sh workbench/computer-use/tests/fixture/build.sh
```

The bundle is `bin/NEXUS Input Fixture.app`, identifier
`com.nexus.workbench.input-fixture`. Launch through the authorized desktop UI
workflow. An optional first executable argument or `NEXUS_INPUT_FIXTURE_STATE`
sets its JSON evidence path; the default is
`NSTemporaryDirectory()/nexus-input-fixture-state.json`.

The content area is 700 × 500 points. The window is not resizable. A plain
NSTextView accepts Unicode, newlines and tabs, with automatic text substitutions
disabled. The lower event probe has a draggable blue 44-point square. The Reset
button clears the text, event history and gesture counters and restores the
square to (80, 80) in probe-local points. Reset generations distinguish test
cases. Evidence writes atomically after native event dispatch, independently of
the helper's action result. The latest 1000 events are retained.

The build also creates `bin/interaction-observer`. This separate, passive
diagnostic executable reads combined/HID event counters, modifier flags and
the frontmost PID. It never reads keyboard contents, installs an event tap or
posts input. The live runner records counts around its deliberate 41-second
wait to distinguish desktop activity from elapsed time.

The Edit menu provides native Undo, Redo, Cut, Copy, Paste and Select All actions
and their normal Command shortcuts. Clipboard actions follow AppKit's normal
responder chain; the fixture does not read or modify the clipboard proactively.

`controls_window_points` uses the helper's selected-window top-left point
coordinates, including the native title bar. `window_screen_frame` uses macOS
screen coordinates with the primary display's top-left origin. Read these live
values instead of assuming a title-bar height. The recorded `window_id` matches
the native WindowServer window number. `text` and `selection_utf16` establish
actual editor acceptance, while the event history establishes received mouse
button, click count, modifier flags, key codes and down/drag/up ordering.

## Deterministic live checks

Keep native input scoped to this fixture. Obtain a fresh snapshot before each
action; verify both the post-action snapshot and this independent JSON file.
Read the state only after `event_sequence` or text/gesture state has changed.

1. Reset. Click in the editor, then type `NEXUS 中文🙂` and require an exact text
   match. Type `\nsecond\tcolumn` and require a literal newline and tab in the
   accepted text (not backslash characters).
2. Press Command+A in the editor and require selection length equal to the
   text's UTF-16 length. Replace with `replacement`, require exact text. Press
   Shift+Left and require a one-unit selection; press Backspace and verify the
   edited text. Inspect key/modifier event evidence for the chord.
3. Click the probe away from the handle: require a leftMouseDown/up pair with
   button 0. Double-click: require a received click count of 2. Right-click:
   require rightMouseDown/up with button 1. Native right clicks intentionally
   do not open a context menu in this fixture.
4. Drag from the live handle center to probe-local (300, 100). Require one
   completed gesture, at least one leftMouseDragged event, down before drag
   before up, no gesture left in progress, and final center within 2 points of
   the requested endpoint. Repeat with a multi-segment path if supported.
5. Use a fresh snapshot, then introduce an independent fixture change through
   the UI. Require the stale action to fail without extra fixture input events.
   Test missing/unknown revision, out-of-window endpoint, malformed chord and
   unsupported key similarly: validation must not emit events.
6. For model-latency coverage, leave a snapshot untouched for over 40 seconds,
   then click the probe. Require the expected received down/up pair; elapsed
   time alone must not reject the action. This is a native acceptance check,
   separate from the helper's unit tests.

These checks do not establish all official app behavior. Record official API
parameters, observed event behavior, test artifact hashes and remaining unknowns
separately from this fixture's independent acceptance evidence.

## System pointer independence

The build also creates `bin/virtual-pointer-probe`. `read` is passive: it reports
the real CGEvent pointer position, the independently read AppKit pointer position,
combined/HID button and modifier state, and the current frontmost PID. It never
installs an event tap or requests permissions. Fixture event evidence additionally
records the actual system pointer and global button state at the moment each
target event is delivered, alongside that event's requested window/screen point.

The explicit `move-fixture window-x window-y` test subcommand posts only a
mouse-move event, with no click, keyboard or drag. It verifies the fixed fixture's
running bundle/PID/window, on-screen bounds, frontmost status, destination inside
the fixture probe, released global buttons/modifiers and existing Accessibility
permission before posting. It does not activate, launch or authorize an app. This
is an authorized synthetic interference probe, not production input behavior.

After launching the rebuilt fixture, run in the NEXUS terminal:

```sh
WORKBENCH_LIVE_VIRTUAL_INPUT=1 node workbench/computer-use/tests/live-virtual-input.cjs
```

Optional `WORKBENCH_LIVE_HELPER` selects the helper binary and
`WORKBENCH_LIVE_REPORT` selects the JSON report path. The test uses only the fixed
fixture, saves independent pointer observations before/after click, text, key,
scroll and drag, and verifies actual native acceptance. During a two-second PID
drag it waits for the fixture's received mouse-down, moves the real system pointer
to another safe point inside the fixture, and verifies the target drag endpoint
and real pointer remain independent. Tests fail if the helper pulls the real
pointer to its virtual coordinates or changes global held buttons/modifiers.

The competition test synthesizes a real system mouse-move event; it does not
claim physical human hardware coverage. Sampled pointer observations and native
fixture event reception also do not prove every application or private official
delivery implementation. The test never reads user applications or their text.
