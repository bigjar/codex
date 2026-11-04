# macOS computer-use helper

This is a Workbench-owned implementation using AppKit/CGEvent and a guarded
window-local coordinate SPI recovered from the official native path. It requires
macOS 14 or newer and is built with the local Apple Swift compiler:

```sh
sh workbench/computer-use/build.sh
node --test workbench/computer-use/tests/helper.test.cjs
```

The build creates a signed `bin/NEXUS Computer Use.app` with a fixed bundle
identifier for OS permission settings. `bin/nexus-computer-use` is a convenience
symlink to its executable. The executable reads one JSON object per stdin line, writes one JSON
result per stdout line. A background reader observes stdin EOF, stops/releases
in-flight gestures, rejects queued mutable operations and exits after buffered
responses. Requests execute sequentially on AppKit's native main loop.
Supported actions are `status`, `request_permissions`, `apps`, `focus`,
`snapshot`, `click`, `drag`, `scroll`, `type` and `key`.

`status` and `apps` do not prompt for OS permission. Only the UI permission
button may invoke `request_permissions`. Both Accessibility and Screen Recording
must be granted to the helper before snapshots or pointer/keyboard input. App
focus is a separate approved reopen/activation operation: it requests the existing
application's main window, restores its focused/main AX window if minimized,
raises it, and waits up to two seconds for frontmost confirmation. It never
starts an unapproved or previously stopped application. Restarting the helper
may be required after changing OS permission. Test runs do not request permission,
capture other applications, focus windows or send input to user applications.

Snapshots require `app_id`, with optional `window_id`. They return the selected
visible window's bounded Accessibility tree and JPEG bytes in
`screenshot: {data, mime_type, width, height}`. The image contains the window
without its shadow. `point_width` and `point_height` are window points;
input coordinates are local points measured from the image's top-left corner.
JPEG raster dimensions may be scaled down to fit the 500 KB evidence limit;
convert raster coordinates proportionally into window points before input.
Capture candidates are matched to the approved running process PID and checked
against WindowServer's on-screen window IDs; SC on-screen-only enumeration and
bundle-name strings are not used as the sole visibility/identity decision.
The focused/main AX window is preferred when no window ID is supplied.
A missing capture candidate is not evidence that the application is closed.

Input requires an explicit `app_id`, `window_id` and the latest `revision`.
Revisions are consumed by every input attempt. Model latency or provider backoff
alone does not expire a revision. Before input, the helper checks session input
event counters, the window AX text and the process/window/focus/bounds. A change
requires a fresh snapshot and a newly chosen target; old coordinates are never
silently applied to refreshed contents. Snapshot reads also reject changes that
occur while capture is in progress. Counters contain no keyboard text and use no
event tap or additional Input Monitoring permission.
The same application and window must still exist, have the same bounds and be
frontmost/focused. Input never activates an application automatically. `focus`
is a separate activation action, subject to the host's app access decision, and
invalidates the revision. Every input result
requires a fresh snapshot to verify what the application actually did.

Input and cancellation releases use `CGEventPostToPid` with the saved approved
PID. Pointer events start as NSEvent with the selected windowNumber, retain
window fields 91/92 and official mouse subtype 3, and carry global and separate
window-local coordinates. `CGEventSetWindowLocation` is resolved from CoreGraphics;
missing SPI, private source or window metadata causes rejection before posting.
There is no global HID fallback, system-pointer warp/restore, or system cursor
hiding. An independent nonactivating, mouse-transparent NSPanel draws the
virtual cursor above the target window and hides on completion/error or exit.
Focus changes stop input instead of reclaiming user focus. Compilation and
successful posting alone do not establish actual pointer isolation.

`click` accepts `x` and `y`, or `element_index` observed in the latest snapshot;
index has precedence when both are supplied. Snapshot AX lines include `[index]`
labels and `elements` contains the visible node bounds in window points. The
helper retains those bounds with the revision and rechecks the node geometry
before selecting its visible center. Unknown/off-window nodes are rejected.
`scroll` accepts `x`, `y` and integer `delta_y`
(positive means downward). `type` accepts up to 2000 UTF-16 units without control
characters except newline and tab. Unicode events are split into at most 20
UTF-16 units without splitting surrogate pairs; newline/tab use native keys.
`click` also accepts `mouse_button` (left/right/middle), `click_count` (1–3),
an optional `key` chord, and `duration_ms` (0–2000). `drag` accepts `from` and
`to` pairs of local points, optional `key`, and `duration_ms` (100–2000, default
500). Both endpoints must be inside the selected window. Drag moves are paced
between a mouse-down and mouse-up. `key` accepts a `+` separated chord, with
optional `duration_ms` (0–2000), common Command/Ctrl/Alt/Shift aliases, left/right
X keysym modifier names, letters/digits, navigation, punctuation and F1–F20.
`plus` denotes the plus character. Physical modifier keys must be released.
The host sends SIGTERM before a bounded hard-stop fallback. The helper tracks
actually posted downs and releases them on termination, EOF or focus loss;
drag cleanup uses the last posted virtual position, never an unvisited endpoint.
Unicode/newline/tab downs participate in tracking. Partly posted actions remain
unknown outcomes and must never be replayed automatically. A hard kill or OS
crash cannot promise cleanup.

Live acceptance uses the separate AppKit fixture described in
`tests/fixture/README.md` and the opt-in `tests/live-input.cjs` runner. Launch
the fixture first, then run the test from the NEXUS terminal so macOS evaluates
the actual host permission attribution. The runner only targets the fixed
fixture bundle ID and observes its independent event/text state, with no model
or network. `WORKBENCH_LIVE_HELPER` selects the packaged helper for installed
regression; `WORKBENCH_LIVE_REPORT` selects the evidence output. Keep the desktop
idle during the deliberate 41-second snapshot wait.

`tests/live-virtual-source.cjs` and `tests/live-virtual-installed.cjs` bind the
source/actual installed helper and verify pointer isolation separately. They
check native acceptance plus two system-pointer reads, global buttons/flags,
a visible nonactivating cursor window, concurrent synthetic real-pointer
movement inside the fixture, and SIGTERM/EOF cleanup. Only the test probe moves
the real pointer, only inside the fixed fixture. This does not establish
universal all-app or physical-hardware compatibility.

The host owns temporary/persistent app access decisions, the global desktop lease, cancellation,
timeouts and unknown-result tracking. macOS desktops are shared across chats;
per-chat metadata does not isolate the actual desktop. Event posting reports
only that input was sent; it does not confirm application acceptance. The host
must treat cancellation or transport loss after sending a mutable action as an
unknown outcome and require readback before another mutation.
