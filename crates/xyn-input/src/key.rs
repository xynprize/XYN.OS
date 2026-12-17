use std::ops::BitOr;

/// Largest key code in the Linux input-event-codes.h namespace.
pub const KEY_MAX: u16 = 0x2ff;
pub(crate) const KEY_COUNT: usize = KEY_MAX as usize + 1;

/// A Linux evdev key code identifying a physical key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyCode(u16);

macro_rules! named_keys {
    ($($name:ident = $value:expr),* $(,)?) => {
        impl KeyCode { $(pub const $name: Self = Self($value);)* }
        /// Names and values from Linux UAPI input-event-codes.h.
        pub const NAMED_KEYS: &[(&str, KeyCode)] = &[$((stringify!($name), KeyCode::$name)),*];
    };
}

named_keys! {
    KEY_ESC = 1, KEY_1 = 2, KEY_2 = 3, KEY_3 = 4, KEY_4 = 5, KEY_5 = 6,
    KEY_6 = 7, KEY_7 = 8, KEY_8 = 9, KEY_9 = 10, KEY_0 = 11, KEY_MINUS = 12,
    KEY_EQUAL = 13, KEY_BACKSPACE = 14, KEY_TAB = 15, KEY_Q = 16, KEY_W = 17,
    KEY_E = 18, KEY_R = 19, KEY_T = 20, KEY_Y = 21, KEY_U = 22, KEY_I = 23,
    KEY_O = 24, KEY_P = 25, KEY_LEFTBRACE = 26, KEY_RIGHTBRACE = 27, KEY_ENTER = 28,
    KEY_LEFTCTRL = 29, KEY_A = 30, KEY_S = 31, KEY_D = 32, KEY_F = 33, KEY_G = 34,
    KEY_H = 35, KEY_J = 36, KEY_K = 37, KEY_L = 38, KEY_SEMICOLON = 39,
    KEY_APOSTROPHE = 40, KEY_GRAVE = 41, KEY_LEFTSHIFT = 42, KEY_BACKSLASH = 43,
    KEY_Z = 44, KEY_X = 45, KEY_C = 46, KEY_V = 47, KEY_B = 48, KEY_N = 49, KEY_M = 50,
    KEY_COMMA = 51, KEY_DOT = 52, KEY_SLASH = 53, KEY_RIGHTSHIFT = 54, KEY_LEFTALT = 56,
    KEY_SPACE = 57, KEY_F1 = 59, KEY_F2 = 60, KEY_F3 = 61, KEY_F4 = 62, KEY_F5 = 63,
    KEY_F6 = 64, KEY_F7 = 65, KEY_F8 = 66, KEY_F9 = 67, KEY_F10 = 68, KEY_F11 = 87,
    KEY_F12 = 88, KEY_KP0 = 82, KEY_KP1 = 79, KEY_KP2 = 80, KEY_KP3 = 81, KEY_KP4 = 75, KEY_KP5 = 76, KEY_KP6 = 77, KEY_KP7 = 71, KEY_KP8 = 72, KEY_KP9 = 73, KEY_KPENTER = 96, KEY_RIGHTCTRL = 97, KEY_SYSRQ = 99, KEY_RIGHTALT = 100,
    KEY_HOME = 102, KEY_UP = 103, KEY_PAGEUP = 104, KEY_LEFT = 105, KEY_RIGHT = 106,
    KEY_END = 107, KEY_DOWN = 108, KEY_PAGEDOWN = 109, KEY_INSERT = 110, KEY_DELETE = 111,
    KEY_MUTE = 113, KEY_VOLUMEDOWN = 114, KEY_VOLUMEUP = 115, KEY_POWER = 116,
    KEY_PAUSE = 119, KEY_LEFTMETA = 125, KEY_RIGHTMETA = 126, KEY_SLEEP = 142,
    KEY_WAKEUP = 143, KEY_CLOSECD = 160, KEY_EJECTCD = 161, KEY_EJECTCLOSECD = 162,
    KEY_NEXTSONG = 163, KEY_PLAYPAUSE = 164, KEY_PREVIOUSSONG = 165, KEY_STOPCD = 166,
    KEY_RECORD = 167, KEY_REWIND = 168, KEY_PLAYCD = 200, KEY_PAUSECD = 201,
    KEY_SUSPEND = 205, KEY_PLAY = 207, KEY_FASTFORWARD = 208, KEY_BASSBOOST = 209,
    KEY_PRINT = 210, KEY_SOUND = 213, KEY_MEDIA = 226, KEY_MICMUTE = 248,
    KEY_POWER2 = 0x164, KEY_AUDIO = 0x188, KEY_VIDEO = 0x189, KEY_SHUFFLE = 0x19a,
    KEY_SLOW = 0x199, KEY_FRAMEBACK = 0x1b4, KEY_FRAMEFORWARD = 0x1b5,
    KEY_MEDIA_REPEAT = 0x1b7, KEY_STOP_RECORD = 0x271, KEY_PAUSE_RECORD = 0x272,
    KEY_SLOWREVERSE = 0x276, KEY_SELECTIVE_SCREENSHOT = 0x27a,
}

impl KeyCode {
    pub const fn new(raw: u16) -> Option<Self> {
        if raw <= KEY_MAX {
            Some(Self(raw))
        } else {
            None
        }
    }

    pub const fn raw(self) -> u16 {
        self.0
    }

    pub const fn modifier(self) -> Option<Modifiers> {
        match self {
            Self::KEY_LEFTCTRL | Self::KEY_RIGHTCTRL => Some(Modifiers::CTRL),
            Self::KEY_LEFTSHIFT | Self::KEY_RIGHTSHIFT => Some(Modifiers::SHIFT),
            Self::KEY_LEFTALT | Self::KEY_RIGHTALT => Some(Modifiers::ALT),
            Self::KEY_LEFTMETA | Self::KEY_RIGHTMETA => Some(Modifiers::SUPER),
            _ => None,
        }
    }
}

/// Left and right physical modifiers collapse to the same logical bit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Modifiers(u8);

impl Modifiers {
    pub const NONE: Self = Self(0);
    pub const CTRL: Self = Self(1);
    pub const ALT: Self = Self(2);
    pub const SHIFT: Self = Self(4);
    pub const SUPER: Self = Self(8);

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub(crate) const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    pub const fn bits(self) -> u8 {
        self.0
    }
}

impl BitOr for Modifiers {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        self.union(rhs)
    }
}

/// An exact modifier set and a physical key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Chord {
    pub key: KeyCode,
    pub modifiers: Modifiers,
}

impl Chord {
    pub const fn new(key: KeyCode, modifiers: Modifiers) -> Self {
        Self { key, modifiers }
    }

    /// Desktop and system bindings always pass through and cannot be rebound.
    pub fn is_reserved(self) -> bool {
        self.modifiers.contains(RESERVED.modifiers)
            || RESERVED.keys.contains(&self.key)
            || RESERVED.chords.iter().any(|pattern| {
                self.key == pattern.key && self.modifiers.contains(pattern.modifiers)
            })
    }

    pub(crate) fn text_owned(self) -> bool {
        use KeyCode as K;
        let plain_or_shift = Modifiers::SHIFT.contains(self.modifiers);
        let text_key = matches!(self.key.raw(), 2..=13 | 16..=27 | 30..=41 | 43..=53 | 57);
        (plain_or_shift && text_key)
            || matches!(
                self.key,
                K::KEY_BACKSPACE
                    | K::KEY_TAB
                    | K::KEY_ENTER
                    | K::KEY_KPENTER
                    | K::KEY_HOME
                    | K::KEY_END
                    | K::KEY_LEFT
                    | K::KEY_RIGHT
                    | K::KEY_UP
                    | K::KEY_DOWN
                    | K::KEY_PAGEUP
                    | K::KEY_PAGEDOWN
                    | K::KEY_INSERT
                    | K::KEY_DELETE
            )
            || (self.modifiers.contains(Modifiers::CTRL)
                && matches!(
                    self.key,
                    K::KEY_A | K::KEY_C | K::KEY_V | K::KEY_X | K::KEY_Y | K::KEY_Z
                ))
    }
}

struct Reservations {
    modifiers: Modifiers,
    keys: &'static [KeyCode],
    chords: &'static [Chord],
}

const CTRL_ALT: Modifiers = Modifiers::CTRL.union(Modifiers::ALT);

/// The desktop owns switching, screenshots, power and physical media controls.
const RESERVED: Reservations = {
    use KeyCode as K;
    Reservations {
        modifiers: Modifiers::SUPER,
        keys: &[
            K::KEY_SYSRQ,
            K::KEY_PRINT,
            K::KEY_SELECTIVE_SCREENSHOT,
            K::KEY_MUTE,
            K::KEY_MICMUTE,
            K::KEY_VOLUMEDOWN,
            K::KEY_VOLUMEUP,
            K::KEY_POWER,
            K::KEY_POWER2,
            K::KEY_SLEEP,
            K::KEY_WAKEUP,
            K::KEY_SUSPEND,
            K::KEY_CLOSECD,
            K::KEY_EJECTCD,
            K::KEY_EJECTCLOSECD,
            K::KEY_NEXTSONG,
            K::KEY_PLAYPAUSE,
            K::KEY_PREVIOUSSONG,
            K::KEY_STOPCD,
            K::KEY_RECORD,
            K::KEY_REWIND,
            K::KEY_PLAYCD,
            K::KEY_PAUSECD,
            K::KEY_PLAY,
            K::KEY_FASTFORWARD,
            K::KEY_BASSBOOST,
            K::KEY_SOUND,
            K::KEY_MEDIA,
            K::KEY_AUDIO,
            K::KEY_VIDEO,
            K::KEY_SHUFFLE,
            K::KEY_SLOW,
            K::KEY_FRAMEBACK,
            K::KEY_FRAMEFORWARD,
            K::KEY_PAUSE_RECORD,
            K::KEY_STOP_RECORD,
            K::KEY_MEDIA_REPEAT,
            K::KEY_SLOWREVERSE,
        ],
        chords: &[
            Chord::new(K::KEY_F1, CTRL_ALT),
            Chord::new(K::KEY_F2, CTRL_ALT),
            Chord::new(K::KEY_F3, CTRL_ALT),
            Chord::new(K::KEY_F4, CTRL_ALT),
            Chord::new(K::KEY_F5, CTRL_ALT),
            Chord::new(K::KEY_F6, CTRL_ALT),
            Chord::new(K::KEY_F7, CTRL_ALT),
            Chord::new(K::KEY_F8, CTRL_ALT),
            Chord::new(K::KEY_F9, CTRL_ALT),
            Chord::new(K::KEY_F10, CTRL_ALT),
            Chord::new(K::KEY_F11, CTRL_ALT),
            Chord::new(K::KEY_F12, CTRL_ALT),
            Chord::new(K::KEY_DELETE, CTRL_ALT),
            Chord::new(K::KEY_TAB, Modifiers::ALT),
            Chord::new(K::KEY_F4, Modifiers::ALT),
        ],
    }
};
