//! Everything X11: the global hotkey, synthesized typing and the status pill.
use std::{collections::HashMap, error::Error, thread::sleep, time::Duration};
use x11rb::{
    COPY_DEPTH_FROM_PARENT, NONE,
    connection::Connection,
    protocol::{
        randr::ConnectionExt as _,
        shape::{self, ConnectionExt as _},
        xkb::{self, ConnectionExt as _},
        xproto::*,
        xtest::ConnectionExt as _,
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

type Res<T> = Result<T, Box<dyn Error>>;
const SHIFT_L: u32 = 0xffe1;
const ESCAPE: u32 = 0xff1b;
const CORE_KBD: xkb::DeviceSpec = 0x100;
const W: u16 = 132;
const H: u16 = 30;
const BARS: usize = 17;

pub enum Look {
    Recording,
    Locked,
    Working,
    Error,
}

pub struct X {
    pub conn: RustConnection,
    root: Window,
    pub hotkey: Keycode,
    pub escape: Keycode,
    win: Window,
    buf: Pixmap,
    gc: Gcontext,
    shown: bool,
}

struct Keymap {
    min: Keycode,
    per: usize,
    syms: Vec<Keysym>,
}

impl Keymap {
    fn load(conn: &RustConnection) -> Res<Self> {
        let (min, max) = (conn.setup().min_keycode, conn.setup().max_keycode);
        let m = conn.get_keyboard_mapping(min, max - min + 1)?.reply()?;
        Ok(Self { min, per: m.keysyms_per_keycode as usize, syms: m.keysyms })
    }

    fn rows(&self) -> impl Iterator<Item = (Keycode, &[Keysym])> {
        self.syms.chunks(self.per).enumerate().map(|(i, r)| (self.min + i as u8, r))
    }

    fn find(&self, sym: Keysym) -> Option<Keycode> {
        self.rows().find(|(_, r)| r.contains(&sym)).map(|(k, _)| k)
    }
}

impl X {
    pub fn open(hotkey: u32) -> Res<Self> {
        let (conn, n) = x11rb::connect(None)?;
        let screen = &conn.setup().roots[n];
        let (root, visual) = (screen.root, screen.root_visual);
        let depth = screen.root_depth;

        conn.xkb_use_extension(1, 0)?.reply()?;
        // Otherwise a held key looks like a stream of release/press pairs.
        let flag = xkb::PerClientFlag::DETECTABLE_AUTO_REPEAT;
        let none = xkb::BoolCtrl::default();
        conn.xkb_per_client_flags(CORE_KBD, flag, flag, none, none, none)?.reply()?;

        let map = Keymap::load(&conn)?;
        let hotkey = map.find(hotkey).ok_or("the hotkey is not on this keyboard layout")?;
        let escape = map.find(ESCAPE).unwrap_or(9);
        conn.grab_key(false, root, ModMask::ANY, hotkey, GrabMode::ASYNC, GrabMode::ASYNC)?
            .check()
            .map_err(|_| "the hotkey is taken; is dict8 already running?")?;

        let (win, buf, gc) = (conn.generate_id()?, conn.generate_id()?, conn.generate_id()?);
        let aux = CreateWindowAux::new().override_redirect(1).background_pixel(0x18181b);
        conn.create_window(
            COPY_DEPTH_FROM_PARENT, win, root, 0, 0, W, H, 0, WindowClass::INPUT_OUTPUT, visual, &aux,
        )?;
        conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_CLASS, AtomEnum::STRING, b"dict8\0dict8\0")?;
        conn.create_pixmap(depth, buf, win, W, H)?;
        conn.create_gc(gc, win, &CreateGCAux::new().graphics_exposures(0))?;
        // Round the ends, and let clicks fall through.
        let r = H as f32 / 2.0;
        let rows: Vec<Rectangle> = (0..H)
            .map(|y| {
                let dy = y as f32 + 0.5 - r;
                let inset = (r - (r * r - dy * dy).sqrt()).round() as u16;
                Rectangle { x: inset as i16, y: y as i16, width: W - 2 * inset, height: 1 }
            })
            .collect();
        let order = ClipOrdering::UNSORTED;
        conn.shape_rectangles(shape::SO::SET, shape::SK::BOUNDING, order, win, 0, 0, &rows)?;
        conn.shape_rectangles(shape::SO::SET, shape::SK::INPUT, order, win, 0, 0, &[])?;
        conn.sync()?;
        Ok(Self { conn, root, hotkey, escape, win, buf, gc, shown: false })
    }

    /// Grabs Escape only while a hands-free recording could be cancelled with it.
    pub fn grab_escape(&self, on: bool) -> Res<()> {
        if on {
            let mode = GrabMode::ASYNC;
            self.conn.grab_key(false, self.root, ModMask::ANY, self.escape, mode, mode)?.ignore_error();
        } else {
            self.conn.ungrab_key(self.escape, self.root, ModMask::ANY)?;
        }
        Ok(self.conn.flush()?)
    }

    /// Typing while a modifier is held would trigger shortcuts.
    pub fn modifiers_held(&self) -> Res<bool> {
        let s = self.conn.xkb_get_state(CORE_KBD)?.reply()?;
        let m = ModMask::SHIFT | ModMask::CONTROL | ModMask::M1 | ModMask::M4;
        Ok(u16::from(s.base_mods) & u16::from(m) != 0)
    }

    pub fn type_text(&self, text: &str, delay: Duration) -> Res<()> {
        let c = &self.conn;
        let map = Keymap::load(c)?;
        let mut keys: HashMap<Keysym, (Keycode, bool)> = HashMap::new();
        for (code, row) in map.rows() {
            for (level, &sym) in row.iter().take(2).enumerate() {
                keys.entry(sym).or_insert((code, level == 1));
            }
        }
        let shift = map.find(SHIFT_L).ok_or("no Shift key")?;
        let spare = map.rows().find(|(_, r)| r.iter().all(|&s| s == NONE)).map(|(k, _)| k);

        let st = c.xkb_get_state(CORE_KBD)?.reply()?;
        let caps = u16::from(st.locked_mods) & u16::from(ModMask::LOCK) != 0;
        // The lookup above is for the first layout, so switch to it while typing.
        self.lock_group(xkb::Group::M1)?;
        let mut remapped = false;
        for ch in text.chars() {
            let ch = match ch {
                '\u{2018}' | '\u{2019}' => '\'',
                '\u{201c}' | '\u{201d}' => '"',
                c if c.is_control() => ' ',
                c => c,
            };
            let sym = if (ch as u32) < 0x100 { ch as u32 } else { 0x0100_0000 | ch as u32 };
            let (code, mut shifted) = match (keys.get(&sym), spare) {
                (Some(&k), _) => k,
                (None, Some(code)) => {
                    // Not on this keyboard: lend it an unused key, giving apps time to notice.
                    c.change_keyboard_mapping(1, code, 2, &[sym, sym])?;
                    c.sync()?;
                    sleep(Duration::from_millis(60));
                    remapped = true;
                    (code, false)
                }
                (None, None) => continue,
            };
            if caps && ch.is_alphabetic() && Some(code) != spare {
                shifted = !shifted;
            }
            let key = |kind, code| c.xtest_fake_input(kind, code, 0, NONE, 0, 0, 0).map(drop);
            if shifted {
                key(KEY_PRESS_EVENT, shift)?;
            }
            key(KEY_PRESS_EVENT, code)?;
            key(KEY_RELEASE_EVENT, code)?;
            if shifted {
                key(KEY_RELEASE_EVENT, shift)?;
            }
            c.sync()?;
            sleep(if Some(code) == spare { Duration::from_millis(60) } else { delay });
        }
        if let (true, Some(code)) = (remapped, spare) {
            c.change_keyboard_mapping(1, code, 2, &[NONE, NONE])?;
        }
        self.lock_group(st.locked_group)?;
        Ok(c.sync()?)
    }

    fn lock_group(&self, group: xkb::Group) -> Res<()> {
        let m = ModMask::default();
        self.conn.xkb_latch_lock_state(CORE_KBD, m, m, true, group, m, false, 0)?;
        Ok(())
    }

    /// Bottom centre of the monitor the pointer is on.
    fn place(&self) -> Res<()> {
        let p = self.conn.query_pointer(self.root)?.reply()?;
        let mons = self.conn.randr_get_monitors(self.root, true)?.reply()?.monitors;
        let inside = |o: i16, len: u16, v: i16| (o as i32..o as i32 + len as i32).contains(&(v as i32));
        let (x, y, w, h) = mons
            .iter()
            .find(|m| inside(m.x, m.width, p.root_x) && inside(m.y, m.height, p.root_y))
            .or(mons.first())
            .map(|m| (m.x, m.y, m.width, m.height))
            .ok_or("no monitor")?;
        let aux = ConfigureWindowAux::new()
            .x(x as i32 + (w as i32 - W as i32) / 2)
            .y(y as i32 + h as i32 - H as i32 - 72)
            .stack_mode(StackMode::ABOVE);
        self.conn.configure_window(self.win, &aux)?;
        Ok(())
    }

    /// Draws one frame. `levels` are recent loudness values, newest last.
    pub fn draw(&mut self, look: Look, levels: &[f32], tick: u32) -> Res<()> {
        if !self.shown {
            self.place()?;
            self.conn.map_window(self.win)?;
            self.shown = true;
        }
        let color = match look {
            Look::Recording => 0xfafafa,
            Look::Locked => 0xfb923c,
            Look::Working => 0x60a5fa,
            Look::Error => 0xef4444,
        };
        let bars: Vec<Rectangle> = (0..BARS)
            .map(|i| {
                let v = match look {
                    Look::Working => 0.25 + 0.25 * (tick as f32 * 0.35 - i as f32 * 0.6).sin(),
                    Look::Error => 0.0,
                    // sqrt, because loudness is not perceived linearly.
                    _ => (levels.len() + i).checked_sub(BARS).map_or(0.0, |j| (levels[j] * 6.0).sqrt().min(1.0)),
                };
                let h = 3 + (v * (H - 13) as f32) as u16;
                Rectangle { x: 16 + i as i16 * 6, y: (H - h) as i16 / 2, width: 3, height: h }
            })
            .collect();
        let c = &self.conn;
        let all = Rectangle { x: 0, y: 0, width: W, height: H };
        c.change_gc(self.gc, &ChangeGCAux::new().foreground(0x18181b))?;
        c.poly_fill_rectangle(self.buf, self.gc, &[all])?;
        c.change_gc(self.gc, &ChangeGCAux::new().foreground(color))?;
        c.poly_fill_rectangle(self.buf, self.gc, &bars)?;
        c.copy_area(self.buf, self.win, self.gc, 0, 0, 0, 0, W, H)?;
        Ok(c.flush()?)
    }

    pub fn hide(&mut self) -> Res<()> {
        if self.shown {
            self.conn.unmap_window(self.win)?;
            self.conn.flush()?;
            self.shown = false;
        }
        Ok(())
    }
}
