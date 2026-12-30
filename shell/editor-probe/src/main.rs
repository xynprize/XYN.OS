//! Stands in for a plugin's editor window inside the shell's window, on X11, and checks what happens.
//!
//! A plugin that shows its editor inside a host is given the host's native window and makes a child
//! window of it, through a connection to the X server of its own. This program does the same, from
//! one connection, and from a second connection it looks at the screen and sends pointer and key
//! presses through XTEST, as a person would. Each question prints one line, `ok` or `FAIL`.
//!
//! Usage: `xyn-editor-probe WINDOW LOG`, where WINDOW is the X11 id of the shell's window (as
//! the shell prints it with `XYN_SHELL_EDITOR=1`) and LOG is the file the shell writes its presses to.
//! On rootless Xwayland in a dedicated Sway test session, add `--sway` for host-window
//! readback and compositor pointer input (requires swaymsg on PATH, one output at scale 1).

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, ConnectionExt as _, CreateGCAux, CreateWindowAux,
    EventMask, ImageFormat, InputFocus, KEY_PRESS_EVENT, KEY_RELEASE_EVENT, MOTION_NOTIFY_EVENT,
    MapState, Rectangle, Window, WindowClass,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

/// Where the editor goes, in the shell's window: over seven strips, their lights and meters.
const AT: (i16, i16) = (190, 100);
const SIZE: (u16, u16) = (240, 160);
/// The editor's own picture: a ground and a square, in colours the shell does not use.
const GROUND: u32 = 0x2E_6B_D8;
const SQUARE: u32 = 0xF0_C0_00;
const SQUARE_AT: (i16, i16, u16) = (20, 20, 40);
/// A press here, in the shell's window, lands on the master strip's plate.
const OUTSIDE: (i16, i16) = (54, 68);

fn expected(x: usize, y: usize) -> u32 {
    let (left, top, side) = (
        SQUARE_AT.0 as usize,
        SQUARE_AT.1 as usize,
        SQUARE_AT.2 as usize,
    );
    if (left..left + side).contains(&x) && (top..top + side).contains(&y) {
        SQUARE
    } else {
        GROUND
    }
}

/// What the editor's own connection has seen.
#[derive(Debug, Default)]
struct Seen {
    shown: AtomicBool,
    presses: AtomicUsize,
    keys: AtomicUsize,
}

struct Probe {
    test: RustConnection,
    root: Window,
    /// Rootless Xwayland has no screen image on its root window (GetImage returns BadMatch).
    parent_readback: Option<Window>,
    /// The editor's place on the screen.
    origin: (i16, i16),
    log: String,
    failed: usize,
}

impl Probe {
    fn say(&mut self, ok: bool, line: String) {
        println!("{}  {line}", if ok { "ok  " } else { "FAIL" });
        if !ok {
            self.failed += 1;
        }
    }

    /// Read the editor's place through the host or screen, never the editor itself.
    fn grab(&self) -> Result<Vec<u32>, Box<dyn Error>> {
        let (window, (x, y)) = match self.parent_readback {
            Some(parent) => (parent, AT),
            None => (self.root, self.origin),
        };
        let image = self
            .test
            .get_image(ImageFormat::Z_PIXMAP, window, x, y, SIZE.0, SIZE.1, !0)?
            .reply()?;
        let pixels = usize::from(SIZE.0) * usize::from(SIZE.1);
        if image.depth != 24 || image.data.len() != pixels * 4 {
            return Err(format!(
                "the screen is not 24 bits in 32 ({} bits, {} bytes)",
                image.depth,
                image.data.len()
            )
            .into());
        }
        Ok(image
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| u32::from_le_bytes([p[0], p[1], p[2], 0]))
            .collect())
    }

    /// How many presses and keys the shell has written to its log.
    fn shell(&self) -> (usize, usize) {
        let text = std::fs::read_to_string(&self.log).unwrap_or_default();
        let count = |what: &str| text.lines().filter(|line| line.starts_with(what)).count();
        (count("shell press"), count("shell key"))
    }

    fn click(&self, x: i16, y: i16) -> Result<(), Box<dyn Error>> {
        if self.parent_readback.is_some() {
            // XTEST cannot drive the compositor's seat on rootless Xwayland.
            let status = std::process::Command::new("swaymsg")
                .arg("-q")
                .arg(format!(
                    "seat seat0 cursor set {x} {y}; seat seat0 cursor press button1; seat seat0 cursor release button1"
                ))
                .status()?;
            if !status.success() {
                return Err(format!("swaymsg failed: {status}").into());
            }
            thread::sleep(Duration::from_millis(400));
            return Ok(());
        }
        self.test
            .xtest_fake_input(MOTION_NOTIFY_EVENT, 0, 0, self.root, x, y, 0)?;
        self.test
            .xtest_fake_input(BUTTON_PRESS_EVENT, 1, 0, self.root, 0, 0, 0)?;
        self.test
            .xtest_fake_input(BUTTON_RELEASE_EVENT, 1, 0, self.root, 0, 0, 0)?;
        self.test.get_input_focus()?.reply()?; // a round trip, so the server has had the presses
        thread::sleep(Duration::from_millis(400));
        Ok(())
    }

    fn key(&self, code: u8) -> Result<(), Box<dyn Error>> {
        self.test
            .xtest_fake_input(KEY_PRESS_EVENT, code, 0, self.root, 0, 0, 0)?;
        self.test
            .xtest_fake_input(KEY_RELEASE_EVENT, code, 0, self.root, 0, 0, 0)?;
        self.test.get_input_focus()?.reply()?; // a round trip, so the server has had the presses
        thread::sleep(Duration::from_millis(400));
        Ok(())
    }
}

fn main() {
    match run() {
        Ok(0) => println!("all checks passed"),
        Ok(failed) => {
            println!("{failed} checks failed");
            std::process::exit(1);
        }
        Err(why) => {
            eprintln!("editor probe: {why}");
            std::process::exit(2);
        }
    }
}

fn run() -> Result<usize, Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    const USAGE: &str = "usage: xyn-editor-probe WINDOW LOG [--sway]";
    let (Some(window), Some(log)) = (args.next(), args.next()) else {
        return Err(USAGE.into());
    };
    let parent: Window = match window.strip_prefix("0x") {
        Some(hex) => u32::from_str_radix(hex, 16)?,
        None => window.parse()?,
    };

    // The plugin's side: a connection of its own, as a plugin in the host's process opens.
    let (plugin, number) = x11rb::connect(None)?;
    let plugin = Arc::new(plugin);
    let screen = plugin.setup().roots[number].clone();
    let (test, _) = x11rb::connect(None)?;

    let shell = test.get_geometry(parent)?.reply()?;
    let place = test
        .translate_coordinates(parent, screen.root, AT.0, AT.1)?
        .reply()?;
    let parent_readback = match args.next().as_deref() {
        None => None,
        Some("--sway") if args.next().is_none() => Some(parent),
        _ => return Err(USAGE.into()),
    };
    let mut probe = Probe {
        test,
        root: screen.root,
        parent_readback,
        origin: (place.dst_x, place.dst_y),
        log,
        failed: 0,
    };
    println!(
        "      the shell's window 0x{parent:x}: {} x {}, {} bits; the editor goes at {},{} in it",
        shell.width, shell.height, shell.depth, AT.0, AT.1
    );

    // What the shell shows there before the editor, three times; pixels that stay the same are its still part.
    thread::sleep(Duration::from_millis(1500));
    let mut before = Vec::new();
    for _ in 0..3 {
        before.push(probe.grab()?);
        thread::sleep(Duration::from_millis(400));
    }
    let still: Vec<bool> = (0..before[0].len())
        .map(|i| before.iter().all(|grab| grab[i] == before[0][i]))
        .collect();

    // The editor: a child of the shell's window, with the screen's own visual, as plugins make it.
    let editor = plugin.generate_id()?;
    let pen = plugin.generate_id()?;
    let mask = EventMask::EXPOSURE
        | EventMask::STRUCTURE_NOTIFY
        | EventMask::BUTTON_PRESS
        | EventMask::KEY_PRESS;
    plugin.create_window(
        screen.root_depth,
        editor,
        parent,
        AT.0,
        AT.1,
        SIZE.0,
        SIZE.1,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new()
            .background_pixel(GROUND)
            .border_pixel(0)
            .colormap(screen.default_colormap)
            .event_mask(mask),
    )?;
    plugin.create_gc(pen, editor, &CreateGCAux::new().foreground(SQUARE))?;
    plugin.map_window(editor)?;
    plugin.flush()?;

    let seen = Arc::new(Seen::default());
    let events = {
        let (plugin, seen) = (Arc::clone(&plugin), Arc::clone(&seen));
        thread::spawn(move || -> Result<(), String> {
            let square = Rectangle {
                x: SQUARE_AT.0,
                y: SQUARE_AT.1,
                width: SQUARE_AT.2,
                height: SQUARE_AT.2,
            };
            loop {
                match plugin.wait_for_event().map_err(|why| why.to_string())? {
                    Event::Expose(event) if event.count == 0 => {
                        plugin
                            .poly_fill_rectangle(editor, pen, &[square])
                            .map_err(|why| why.to_string())?;
                        plugin.flush().map_err(|why| why.to_string())?;
                        seen.shown.store(true, Ordering::SeqCst);
                    }
                    Event::ButtonPress(_) => {
                        seen.presses.fetch_add(1, Ordering::SeqCst);
                    }
                    Event::KeyPress(_) => {
                        seen.keys.fetch_add(1, Ordering::SeqCst);
                    }
                    Event::DestroyNotify(event) if event.window == editor => return Ok(()),
                    _ => {}
                }
            }
        })
    };
    let started = Instant::now();
    while !seen.shown.load(Ordering::SeqCst) && started.elapsed() < Duration::from_secs(3) {
        thread::sleep(Duration::from_millis(20));
    }

    let state = probe.test.get_window_attributes(editor)?.reply()?.map_state;
    let tree = probe.test.query_tree(editor)?.reply()?;
    probe.say(
        state == MapState::VIEWABLE && tree.parent == parent,
        format!(
            "the editor is a child of the shell's window and is shown ({state:?}, parent 0x{:x})",
            tree.parent
        ),
    );

    // Whatever the shell draws, the editor's picture stays whole.
    let mut worst = 0;
    for _ in 0..10 {
        let grab = probe.grab()?;
        let wrong = grab
            .iter()
            .enumerate()
            .filter(|&(i, &pixel)| {
                pixel != expected(i % usize::from(SIZE.0), i / usize::from(SIZE.0))
            })
            .count();
        worst = worst.max(wrong);
        thread::sleep(Duration::from_millis(100));
    }
    probe.say(
        worst == 0,
        format!("the shell does not draw over the editor: ten looks in one second, at most {worst} of its {} pixels wrong", still.len()),
    );

    // A press on the editor goes to the editor, and not to the shell.
    let centre = (
        probe.origin.0 + SIZE.0 as i16 / 2,
        probe.origin.1 + SIZE.1 as i16 / 2,
    );
    let (presses, keys) = probe.shell();
    probe.click(centre.0, centre.1)?;
    let (editor_presses, shell_presses) = (
        seen.presses.load(Ordering::SeqCst),
        probe.shell().0 - presses,
    );
    probe.say(
        editor_presses == 1 && shell_presses == 0,
        format!("a press on the editor reaches the editor ({editor_presses}) and not the shell ({shell_presses})"),
    );

    // The window manager would give the shell's window the keyboard; with the pointer on the editor, keys go to it.
    let setup = plugin.setup();
    let (low, high) = (setup.min_keycode, setup.max_keycode);
    let map = probe
        .test
        .get_keyboard_mapping(low, high - low + 1)?
        .reply()?;
    let per = usize::from(map.keysyms_per_keycode);
    let a = (0..map.keysyms.len() / per)
        .find(|&i| map.keysyms[i * per] == 0x61)
        .map(|i| low + i as u8)
        .ok_or("no key gives the letter a")?;
    probe
        .test
        .set_input_focus(InputFocus::PARENT, parent, x11rb::CURRENT_TIME)?;
    probe.key(a)?;
    let (editor_keys, shell_keys) = (seen.keys.load(Ordering::SeqCst), probe.shell().1 - keys);
    probe.say(
        editor_keys == 1 && shell_keys == 0,
        format!("with the shell's window focused and the pointer on the editor, a key reaches the editor ({editor_keys}) and not the shell ({shell_keys})"),
    );

    // The editor closes: the shell paints its own picture where the editor was.
    plugin.destroy_window(editor)?;
    plugin.flush()?;
    events
        .join()
        .map_err(|_| "the editor's thread panicked")??;
    thread::sleep(Duration::from_millis(500));
    let after = probe.grab()?;
    let compared = still.iter().filter(|&&s| s).count();
    let wrong = (0..after.len())
        .filter(|&i| still[i] && after[i] != before[2][i])
        .count();
    let editor_left = after
        .iter()
        .filter(|&&p| p == GROUND || p == SQUARE)
        .count();
    let share = wrong as f64 / compared.max(1) as f64;
    probe.say(
        share <= 0.005 && editor_left == 0,
        format!(
            "the shell paints where the editor was: {wrong} of the {compared} still pixels differ from before ({:.2}%; limit 0.5%), {editor_left} pixels of the editor's colours left",
            share * 100.0
        ),
    );

    // And the shell still has the pointer and the keyboard outside the editor.
    let outside = probe
        .test
        .translate_coordinates(parent, probe.root, OUTSIDE.0, OUTSIDE.1)?
        .reply()?;
    let (presses, keys) = probe.shell();
    probe.click(outside.dst_x, outside.dst_y)?;
    probe.key(a)?;
    // The X round trip confirms delivery to the server, not that Iced has processed
    // the event. A software-rendered guest can take longer than one sampling delay.
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        let (p, k) = probe.shell();
        if p > presses && k > keys {
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
    let (now_presses, now_keys) = probe.shell();
    probe.say(
        now_presses == presses + 1 && now_keys == keys + 1,
        format!(
            "after the editor, the shell gets a press ({}) and a key ({}) again",
            now_presses - presses,
            now_keys - keys
        ),
    );
    Ok(probe.failed)
}
