# X11 window placement

A window manager can move and resize a window before publishing its state. Keep the last confirmed normal frame through that sequence, and use the frame before a state-first resize when the user maximizes immediately after resizing (#15465).
