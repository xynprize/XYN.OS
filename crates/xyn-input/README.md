# XynOS keyboard input

Off, Studio, Piano and Typing are keyboard layers inside the single XynOS
Music environment. The shell supplies window and text-widget focus and
renders each `ModeChanged` event. Only the focused window can consume keys.

`Keymap::defaults()` uses Ctrl+T to switch Studio and Piano, and
Ctrl+Shift+T to switch Off or resume the last layer. Supply different
bindings to change the defaults. Off passes plain keys to the app.
Only explicitly mapped Off chords can act. Typing temporarily overrides
the selected layer and leaves text entry and widget-owned shortcuts alone.
Desktop shortcuts including all Super chords stay with the desktop.

Bindings identify Linux evdev physical keys and exact logical modifier
sets. A consumed key's release and repeats are suppressed without
repeating its action. Consumers should dispatch only `Target::Action`
to the action registry. The resolver performs no I/O and allocates its
fixed lookup table during keymap construction.
