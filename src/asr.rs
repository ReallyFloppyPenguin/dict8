//! Microphone capture and the speech-recognition worker.
use crate::config::Config;
use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig};
use std::{
    io::{self, Read},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        mpsc::{Receiver, RecvTimeoutError, Sender},
    },
    thread,
};

pub const RATE: usize = 16_000;
const BLOCK: usize = 512; // 32 ms
const CHUNK_MIN: usize = 12 * RATE; // past this, transcribe at the next pause
const CHUNK_MAX: usize = 25 * RATE; // past this, cut at the quietest recent spot
const PAUSE: usize = RATE * 2 / 5;
const SILENCE: f32 = 0.002;

pub enum Msg {
    Begin,
    Audio(Vec<f32>),
    End { cancelled: bool },
}

fn rms(s: &[f32]) -> f32 {
    (s.iter().map(|x| x * x).sum::<f32>() / s.len().max(1) as f32).sqrt()
}

/// A live recording. Dropping it closes the microphone, which ends the session.
pub struct Recording {
    child: Child,
    level: Arc<AtomicU32>,
    cancelled: Arc<AtomicBool>,
}

impl Recording {
    pub fn start(tx: Sender<Msg>) -> io::Result<Self> {
        let mut child = Command::new("parecord")
            .args(["--raw", "--format=s16le", "--rate=16000", "--channels=1"])
            .args(["--latency-msec=30", "--client-name=dict8"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut pipe = child.stdout.take().unwrap();
        let level = Arc::new(AtomicU32::new(0));
        let cancelled = Arc::new(AtomicBool::new(false));
        let (lv, ca) = (level.clone(), cancelled.clone());
        thread::spawn(move || {
            let _ = tx.send(Msg::Begin);
            let mut buf = [0u8; BLOCK * 2];
            while pipe.read_exact(&mut buf).is_ok() {
                let pcm: Vec<f32> =
                    buf.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
                lv.store(rms(&pcm).to_bits(), Relaxed);
                let _ = tx.send(Msg::Audio(pcm));
            }
            let _ = tx.send(Msg::End { cancelled: ca.load(Relaxed) });
        });
        Ok(Self { child, level, cancelled })
    }

    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Relaxed))
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Relaxed);
    }

    /// True if the recorder quit by itself (no sound server, no microphone...).
    pub fn died(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn load(cfg: &Config) -> Result<OfflineRecognizer, String> {
    let file = |name: &str| {
        let p = cfg.model_dir.join(name);
        // sherpa-onnx aborts the process on a missing file, so check first.
        if p.is_file() { Ok(Some(p.to_string_lossy().into_owned())) } else { Err(format!("missing {}, run install.sh", p.display())) }
    };
    let mut c = OfflineRecognizerConfig::default();
    c.model_config.moonshine.encoder = file("encoder_model.ort")?;
    c.model_config.moonshine.merged_decoder = file("decoder_model_merged.ort")?;
    c.model_config.tokens = file("tokens.txt")?;
    c.model_config.num_threads = cfg.threads;
    OfflineRecognizer::create(&c).ok_or_else(|| "could not load the speech model".into())
}

/// Where to cut `pcm` so that a finished chunk can be transcribed while recording goes on.
fn cut_point(pcm: &[f32]) -> Option<usize> {
    let n = pcm.len();
    if n < CHUNK_MIN {
        return None;
    }
    if rms(&pcm[n - PAUSE..]) < 0.25 * rms(pcm) {
        return Some(n - PAUSE / 2);
    }
    if n < CHUNK_MAX {
        return None;
    }
    let win = RATE / 10;
    (n - 8 * RATE..n - win)
        .step_by(win / 2)
        .min_by(|&a, &b| rms(&pcm[a..a + win]).total_cmp(&rms(&pcm[b..b + win])))
        .map(|i| i + win / 2)
}

fn transcribe(rec: &OfflineRecognizer, pcm: &[f32], out: &mut String) {
    // Models invent words when fed silence.
    if pcm.len() < RATE / 5 || !pcm.chunks(RATE / 10).any(|w| rms(w) > SILENCE) {
        return;
    }
    // Without margins around the speech the model garbles or invents words at the edges.
    let margin = [0.0; RATE / 4];
    let s = rec.create_stream();
    s.accept_waveform(RATE as i32, &[&margin, pcm, &margin].concat());
    rec.decode(&s);
    if let Some(r) = s.get_result() {
        out.push_str(r.text.trim());
        out.push(' ');
    }
}

/// Runs until `rx` closes. Sends exactly one result per Begin/End session.
pub fn worker(cfg: &Config, rx: Receiver<Msg>, tx: Sender<Result<String, String>>) {
    let mut rec: Option<OfflineRecognizer> = None;
    let mut error = String::new();
    let (mut pcm, mut text) = (Vec::new(), String::new());
    loop {
        let msg = if rec.is_some() && !cfg.unload_after.is_zero() {
            match rx.recv_timeout(cfg.unload_after) {
                Err(RecvTimeoutError::Timeout) => {
                    rec = None;
                    trim_heap();
                    continue;
                }
                r => r.ok(),
            }
        } else {
            rx.recv().ok()
        };
        match msg {
            None => return,
            Some(Msg::Begin) => {
                pcm.clear();
                text.clear();
                if rec.is_none() {
                    match load(cfg) {
                        Ok(r) => rec = Some(r),
                        Err(e) => error = e,
                    }
                }
            }
            Some(Msg::Audio(a)) => {
                pcm.extend(a);
                if let (Some(r), Some(cut)) = (&rec, cut_point(&pcm)) {
                    transcribe(r, &pcm[..cut], &mut text);
                    pcm.drain(..cut);
                }
            }
            Some(Msg::End { cancelled }) => {
                let result = match &rec {
                    _ if cancelled => Ok(String::new()),
                    None => Err(error.clone()),
                    Some(r) => {
                        transcribe(r, &pcm, &mut text);
                        Ok(crate::text::clean(&text, &cfg.replace))
                    }
                };
                pcm = Vec::new();
                if tx.send(result).is_err() {
                    return;
                }
            }
        }
    }
}

/// Hands freed model memory back to the OS; glibc otherwise keeps it.
fn trim_heap() {
    unsafe extern "C" {
        fn malloc_trim(pad: usize) -> i32;
    }
    unsafe { malloc_trim(0) };
}

/// Feeds a WAV file through the same path as live audio.
pub fn feed_wav(path: &str, tx: Sender<Msg>) -> Result<(), String> {
    let w = sherpa_onnx::Wave::read(path).ok_or("cannot read WAV file")?;
    if w.sample_rate() as usize != RATE {
        return Err(format!("{path}: need 16 kHz mono 16-bit, got {} Hz", w.sample_rate()));
    }
    let _ = tx.send(Msg::Begin);
    for b in w.samples().chunks(BLOCK) {
        let _ = tx.send(Msg::Audio(b.to_vec()));
    }
    let _ = tx.send(Msg::End { cancelled: false });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(secs: f32, amp: f32) -> Vec<f32> {
        (0..(secs * RATE as f32) as usize).map(|i| amp * (i as f32 * 0.2).sin()).collect()
    }

    #[test]
    fn cuts_only_at_pauses_until_forced() {
        assert_eq!(cut_point(&tone(5.0, 0.0)), None);
        assert_eq!(cut_point(&tone(15.0, 0.3)), None);
        let mut a = tone(13.0, 0.3);
        a.extend(tone(0.4, 0.001));
        assert_eq!(cut_point(&a), Some(a.len() - PAUSE / 2));
        let mut b = tone(20.0, 0.3);
        b.extend(tone(0.2, 0.05));
        b.extend(tone(5.0, 0.3));
        let cut = cut_point(&b).unwrap() as f32 / RATE as f32;
        assert!((20.0..20.2).contains(&cut), "{cut}");
    }
}
