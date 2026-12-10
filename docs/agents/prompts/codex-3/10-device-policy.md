Effort: high (block D, prompts 09 to 12)

# 10: Device unplug and replug policy (T15)

Branch: `codex/c3-device-policy`, from 09's branch. Code in `crates/xyn-trace`.

T15 asks for no unsafe output, preserved state and reconnect with consent when an audio interface is unplugged and plugged back in. Build the pure decision layer for that, driven by 09's events. It makes decisions; a later adapter carries them out.

- Identify devices by stable properties (bus path, serial, vendor and product, card profile), never by node ID. A replugged device must be recognised as the same device.
- On unplug: mark affected streams and routes, return a "hold output" decision for routes that fed the device, and remember the route set.
- On replug of the same device: offer the remembered routes back. Restore them automatically only if a stored per-device setting says so. Otherwise return a decision that needs the user's consent.
- A different device that takes the same name never gets the old routes without consent.
- Defer disruptive changes such as a rate or buffer change while the transport is recording. Return a deferred decision with the reason.

Done when tests cover: unplug while playing, unplug while recording (deferred), same-device replug with and without auto-restore, a look-alike device needing consent, two identical interfaces told apart by serial or bus path, and a flapping device (fast unplug and replug) settling without duplicated routes.
