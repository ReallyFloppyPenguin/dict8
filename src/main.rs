mod asr;
mod config;
mod text;
mod x;

use asr::Recording;
use std::{
    error::Error,
    process::{Command, ExitCode},
    sync::mpsc::channel,
    thread,
    time::{Duration, Instant},
};
use x::{Look, X};
use x11rb::{connection::Connection, protocol::Event};

const FRAME: Duration = Duration::from_millis(30);
/// A shorter press than this switches to hands-free.
const TAP: Duration = Duration::from_millis(300);
/// People let go of the key while finishing the last word.
const TAIL: Duration = Duration::from_millis(200);
const ERROR_SHOWN: Duration = Duration::from_millis(1500);

const HELP: &str = "dict8: hold Right Ctrl, speak, let go.

  dict8            run in the background of your X11 session
  dict8 FILE.wav   transcribe a 16 kHz mono WAV file to stdout

Hold the key to talk, or tap it to talk hands-free and tap again to finish.
Escape cancels. Settings: ~/.config/dict8/config";

struct Session {
    rec: Recording,
    since: Instant,
    locked: bool,
    /// Set once the user is done; the mic closes after TAIL.
    stopping: Option<Instant>,
}

fn main() -> ExitCode {
    let arg = std::env::args().nth(1);
    let r = match arg.as_deref() {
        None => run(),
        Some("-h" | "--help") => {
            println!("{HELP}");
            Ok(())
        }
        Some(path) => transcribe_file(path),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("dict8: {e}");
            ExitCode::FAILURE
        }
    }
}

fn transcribe_file(path: &str) -> Result<(), Box<dyn Error>> {
    let cfg = config::Config::load()?;
    let (tx, rx) = channel();
    let (out_tx, out_rx) = channel();
    asr::feed_wav(path, tx)?;
    asr::worker(&cfg, rx, out_tx);
    println!("{}", out_rx.recv()??);
    Ok(())
}

fn report(e: &str) {
    eprintln!("dict8: {e}");
    if let Ok(mut c) = Command::new("notify-send").args(["-a", "dict8", "dict8", e]).spawn() {
        thread::spawn(move || c.wait());
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let cfg: &'static config::Config = Box::leak(Box::new(config::Config::load()?));
    let mut x = X::open(cfg.hotkey)?;
    let (tx, rx) = channel();
    let (out_tx, out_rx) = channel();
    thread::spawn(move || asr::worker(cfg, rx, out_tx));

    let mut session: Option<Session> = None;
    let mut key_down = false;
    let mut waiting = 0; // sessions started whose text has not come back
    let mut ready = String::new(); // text to type as soon as it is safe
    let mut error_until: Option<Instant> = None;
    let mut levels: Vec<f32> = Vec::new();
    let mut tick = 0u32;

    loop {
        let idle = session.is_none() && waiting == 0 && ready.is_empty() && error_until.is_none();
        let event = if idle {
            x.hide()?;
            Some(x.conn.wait_for_event()?)
        } else {
            x.conn.poll_for_event()?
        };

        match event {
            Some(Event::KeyPress(e)) if e.detail == x.hotkey => {
                if key_down {
                    continue; // auto-repeat
                }
                key_down = true;
                match &mut session {
                    Some(s) => {
                        if s.locked {
                            x.grab_escape(false)?;
                        }
                        s.stopping.get_or_insert_with(Instant::now);
                    }
                    None => match Recording::start(tx.clone()) {
                        Ok(rec) => {
                            levels.clear();
                            waiting += 1;
                            session = Some(Session { rec, since: Instant::now(), locked: false, stopping: None });
                        }
                        Err(e) => {
                            report(&format!("cannot run parecord (package pulseaudio-utils): {e}"));
                            error_until = Some(Instant::now() + ERROR_SHOWN);
                        }
                    },
                }
                continue;
            }
            Some(Event::KeyRelease(e)) if e.detail == x.hotkey => {
                key_down = false;
                if let Some(s) = &mut session
                    && !s.locked
                    && s.stopping.is_none()
                {
                    if s.since.elapsed() < TAP {
                        s.locked = true;
                        x.grab_escape(true)?;
                    } else {
                        s.stopping = Some(Instant::now());
                    }
                }
                continue;
            }
            // Any other key while holding means the hotkey was meant as a normal modifier.
            Some(Event::KeyPress(e)) if key_down || e.detail == x.escape => {
                if let Some(s) = session.take() {
                    if s.locked {
                        x.grab_escape(false)?;
                    }
                    s.rec.cancel();
                }
                continue;
            }
            Some(_) => continue,
            None => {}
        }

        // No events left: one frame of housekeeping.
        if let Some(s) = &mut session {
            levels.push(s.rec.level());
            if s.rec.died() {
                report("recording stopped; is a microphone connected?");
                error_until = Some(Instant::now() + ERROR_SHOWN);
                if s.locked {
                    x.grab_escape(false)?;
                }
                session = None;
            } else if s.stopping.is_some_and(|t| t.elapsed() >= TAIL) {
                session = None;
            }
        }
        while let Ok(result) = out_rx.try_recv() {
            waiting -= 1;
            match result {
                Ok(t) if t.is_empty() => {}
                Ok(t) => {
                    ready.push_str(&t);
                    ready.push(' ');
                }
                Err(e) => {
                    report(&e);
                    error_until = Some(Instant::now() + ERROR_SHOWN);
                }
            }
        }
        if !ready.is_empty() && session.is_none() && !key_down && !x.modifiers_held()? {
            x.hide()?;
            x.type_text(&ready, cfg.type_delay)?;
            ready.clear();
            continue;
        }
        error_until = error_until.filter(|t| *t > Instant::now());

        let look = match &session {
            Some(s) if s.stopping.is_some() => Look::Working,
            Some(s) if s.locked => Look::Locked,
            Some(_) => Look::Recording,
            None if error_until.is_some() => Look::Error,
            None => Look::Working,
        };
        tick = tick.wrapping_add(1);
        x.draw(look, &levels, tick)?;
        thread::sleep(FRAME);
    }
}
