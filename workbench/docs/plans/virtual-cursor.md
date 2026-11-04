# Virtual cursor and targeted input

Requested outcome: NEXUS displays its own non-interactive cursor and sends
approved window input to the selected process without moving the system pointer.

1. Reuse REA target identity and recover bounded official cursor/event paths.
   Distinguish window-local event metadata, PID delivery and visual overlay.
2. Replace global HID posting, including cancellation releases, with PID-bound
   delivery. Keep process/window identity, snapshot and focus checks. Draw a
   non-activating, mouse-transparent cursor; never warp/restore the system mouse
   or silently fall back to global posting.
3. Verify independent fixture acceptance and unchanged system pointer for
   click/buttons, type/chords, scroll, drag and cancellation. Move the real
   pointer within the synthetic fixture during a drag to prove separation.
4. Rebuild/sign/install the owned desktop helper, repeat actual packaged checks,
   update runtime/testing/migration evidence. Preserve the previous installed
   package as rollback; no user-app message sending or paid model evaluation.

Progress: official virtual-window/PID/window-metadata paths have bounded static
evidence, including the SPI symbol hash match. The owned helper now implements
the candidate route, an AppKit cursor panel, exact held-input cleanup and an EOF
monitor. Swift inert checks and four native/PTC e2e checks pass. Source live
attempts exposed empty NSRunningApplication results; the AppKit entry point was
corrected to run its native main loop. Actual acceptance of that correction,
source/installed pointer isolation, and release are pending; the installed
production app is still the previous version.
