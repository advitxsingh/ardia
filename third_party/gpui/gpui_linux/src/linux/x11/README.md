# X11 window placement

A window manager can move and resize a window before publishing its state. Keep the last confirmed normal frame through that sequence, and use the frame before a state-first resize when the user maximizes immediately after resizing (#15465).

Call `confirm_window_bounds()` when saving a settled frame. If an external maximize sends geometry first, X11 cannot distinguish a just-finished resize from an intermediate step of that maximize. The last confirmed frame wins in that case.
