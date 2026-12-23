# X11 window placement

A window manager can move and resize a window before publishing its state. Keep the last confirmed normal frame through that sequence, and use the frame before a state-first resize when the user maximizes immediately after resizing (#15465).

Call `confirm_window_bounds()` when saving a settled frame. If an external maximize sends geometry first, X11 cannot distinguish a just-finished resize from an intermediate step of that maximize. The last confirmed frame wins in that case.

Property notifications carry the atom but no value. If a focus notification is still queued when the window manager publishes maximization, both notifications can read the same maximized state. The restore frame then stays at the confirmed size. For a framed window whose live size has already advanced, X11 also lacks the old screen position unless the manager sends a synthetic configure.

A frame change on each side of a state notification can mean a quick resize and maximize, or a maximize and quick restore. When the state clears before either frame settles, use the latest geometry provisionally until the restore configure arrives. A direct switch between managed modes preserves the normal frame.

If no configure arrives within the 250 ms save delay, an entering window keeps its last confirmed normal frame and a restoring window accepts its live geometry. A later restore configure updates the saved frame again.
