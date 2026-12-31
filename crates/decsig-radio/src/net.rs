// made by CasualArclamp
//! Receivers on a different computer: an rtl_tcp server and an SDR++ server.
//!
//! The SDR++ protocol comes from its source (`server_protocol.h`, GPL-3, (C) Alexandre Rouma)
//! and from the client in DecAero (same author).

use crate::rtl_chip::{Direct, GAINS_DB10};
use crate::{Control, Options, Radio, Result, rtl};
use decsig_dsp::C32;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
use std::time::Duration;

fn connect(address: &str, port: u16) -> Result<TcpStream> {
    let a = address.trim();
    if a.is_empty() {
        return Err("give the address of the server".into());
    }
    let full = if a.contains(':') { a.to_string() } else { format!("{a}:{port}") };
    let to = full.to_socket_addrs().map_err(|e| format!("{full}: {e}"))?.next().ok_or(format!("{full}: no such address"))?;
    let s = TcpStream::connect_timeout(&to, Duration::from_secs(5)).map_err(|e| format!("{full}: {e}"))?;
    let _ = s.set_nodelay(true);
    let _ = s.set_read_timeout(Some(Duration::from_secs(6)));
    Ok(s)
}

/// Blocks from the reader thread.
struct Feed {
    rx: Receiver<Vec<C32>>,
    lost: Arc<AtomicU64>,
    why: Arc<Mutex<String>>,
    /// Samples to ignore after a new frequency.
    skip: usize,
}

struct Sender {
    tx: SyncSender<Vec<C32>>,
    lost: Arc<AtomicU64>,
    why: Arc<Mutex<String>>,
}

fn feed() -> (Sender, Feed) {
    let (tx, rx) = sync_channel(64);
    let (lost, why): (Arc<AtomicU64>, Arc<Mutex<String>>) = Default::default();
    (Sender { tx, lost: lost.clone(), why: why.clone() }, Feed { rx, lost, why, skip: 0 })
}

impl Sender {
    fn send(&self, b: Vec<C32>) -> bool {
        match self.tx.try_send(b) {
            Err(TrySendError::Full(_)) => {
                self.lost.fetch_add(1, Ordering::Relaxed);
                true
            }
            r => r.is_ok(),
        }
    }
}

impl Feed {
    fn read(&mut self, out: &mut Vec<C32>) -> Result<()> {
        loop {
            let b = self.rx.recv_timeout(Duration::from_secs(6)).map_err(|_| {
                let w = self.why.lock().unwrap().clone();
                if w.is_empty() { "the server gives no samples".to_string() } else { w }
            })?;
            if self.skip >= b.len() {
                self.skip -= b.len();
                continue;
            }
            out.extend_from_slice(&b[self.skip..]);
            self.skip = 0;
            return Ok(());
        }
    }
    fn moved(&mut self, rate: f64) {
        while self.rx.try_recv().is_ok() {}
        self.skip = (rate * 0.15) as usize;
    }
}

pub struct RtlTcp {
    s: TcpStream,
    feed: Feed,
    rate: f64,
    centre: f64,
    /// The tuner has its own HF input (R828D, for example the Blog V4).
    converter: bool,
    path: usize,
    direct: Direct,
    agc: bool,
    gain: usize,
    ppm: f64,
}

impl RtlTcp {
    pub fn open(o: &Options) -> Result<Self> {
        let mut s = connect(&o.address, 1234)?;
        let mut h = [0u8; 12];
        s.read_exact(&mut h).map_err(|e| format!("the server gives no answer ({e})"))?;
        if h[..4] != *b"RTL0" {
            return Err("this is not an rtl_tcp server".into());
        }
        let tuner = u32::from_be_bytes(h[4..8].try_into().unwrap());
        let (to, feed) = feed();
        let mut r = s.try_clone().map_err(|e| e.to_string())?;
        std::thread::spawn(move || {
            let mut b = vec![0u8; 65536];
            loop {
                if let Err(e) = r.read_exact(&mut b) {
                    *to.why.lock().unwrap() = format!("the connection stopped ({e})");
                    return;
                }
                let x = b.chunks_exact(2).map(|p| C32::new(f32::from(p[0]) - 127.5, f32::from(p[1]) - 127.5) / 128.0).collect();
                if !to.send(x) {
                    return;
                }
            }
        });
        let mut r = Self {
            s,
            feed,
            rate: o.rate(),
            centre: 0.0,
            converter: tuner == 6,
            path: 0,
            direct: Direct::Off,
            agc: false,
            gain: 16,
            ppm: 0.0,
        };
        r.command(2, r.rate as u32)?;
        r.set("gain", 16.0)?;
        r.tune(o.hz)?;
        Ok(r)
    }

    fn command(&mut self, c: u8, v: u32) -> Result<()> {
        let mut b = vec![c];
        b.extend(v.to_be_bytes());
        self.s.write_all(&b).map_err(|e| format!("the connection stopped ({e})"))
    }
}

impl Radio for RtlTcp {
    fn name(&self) -> String {
        format!("rtl_tcp ({})", if self.direct == Direct::Off { "tuner" } else { "direct sampling" })
    }
    fn rate(&self) -> f64 {
        self.rate
    }
    fn range(&self) -> (f64, f64) {
        (0.0, 1766e6)
    }
    fn centre(&self) -> f64 {
        self.centre
    }
    fn tune(&mut self, hz: f64) -> Result<()> {
        let d = rtl::direct(self.path, self.converter, hz);
        if d != self.direct {
            self.command(9, [Direct::Off, Direct::I, Direct::Q].iter().position(|x| *x == d).unwrap() as u32)?;
            self.direct = d;
        }
        self.centre = hz.round();
        self.command(1, self.centre as u32)?;
        self.feed.moved(self.rate);
        Ok(())
    }
    fn read(&mut self, out: &mut Vec<C32>) -> Result<()> {
        self.feed.read(out)
    }
    fn controls(&self) -> Vec<Control> {
        let gains: Vec<String> = GAINS_DB10.iter().map(|g| format!("{:.1} dB", f64::from(*g) / 10.0)).collect();
        vec![
            Control::choice("path", "HF input", &rtl::PATHS, self.path),
            Control::switch("agc", "Tuner AGC", self.agc),
            Control::choice("gain", "Gain", &gains.iter().map(String::as_str).collect::<Vec<_>>(), self.gain),
            Control::slider("ppm", "Correction", [-100.0, 100.0, 1.0], "ppm", self.ppm),
        ]
    }
    fn set(&mut self, key: &str, value: f64) -> Result<()> {
        match key {
            "path" => {
                self.path = value as usize;
                self.tune(self.centre)
            }
            "agc" => {
                self.agc = value > 0.5;
                self.command(3, u32::from(!self.agc))
            }
            "gain" => {
                self.gain = (value as usize).min(GAINS_DB10.len() - 1);
                self.agc = false;
                self.command(3, 1)?;
                self.command(4, u32::from(GAINS_DB10[self.gain]))
            }
            "ppm" => {
                self.ppm = value.round();
                self.command(5, self.ppm as i32 as u32)
            }
            _ => Ok(()),
        }
    }
    fn lost(&self) -> u64 {
        self.feed.lost.load(Ordering::Relaxed)
    }
}

impl Drop for RtlTcp {
    fn drop(&mut self) {
        let _ = self.s.shutdown(std::net::Shutdown::Both);
    }
}

const COMMAND: u32 = 0;
const BASEBAND: u32 = 2;
const PACKED: u32 = 3;
const START: u32 = 2;
const STOP: u32 = 3;
const FREQUENCY: u32 = 4;
const SAMPLE_TYPE: u32 = 6;
const COMPRESSION: u32 = 7;
const SAMPLE_RATE: u32 = 0x80;
const DISCONNECT: u32 = 0x81;

pub struct SdrPp {
    s: TcpStream,
    feed: Feed,
    rate: f64,
    centre: f64,
}

fn word(b: &[u8]) -> u32 {
    b.get(..4).map_or(u32::MAX, |b| u32::from_le_bytes(b.try_into().unwrap()))
}

fn packet(s: &mut TcpStream) -> std::io::Result<(u32, Vec<u8>)> {
    let mut h = [0u8; 8];
    s.read_exact(&mut h)?;
    let size = word(&h[4..]) as usize;
    if !(8..=64 << 20).contains(&size) {
        return Err(std::io::Error::other(format!("a packet of {size} bytes")));
    }
    let mut b = vec![0; size - 8];
    s.read_exact(&mut b)?;
    Ok((word(&h), b))
}

fn send(s: &mut TcpStream, command: u32, data: &[u8]) -> Result<()> {
    let mut b = vec![];
    [COMMAND, 12 + data.len() as u32, command].iter().for_each(|w| b.extend(w.to_le_bytes()));
    b.extend(data);
    s.write_all(&b).map_err(|e| format!("the connection stopped ({e})"))
}

/// The rate in a command packet. An error: the server has another client.
fn told(b: &[u8]) -> Result<Option<f64>> {
    match word(b) {
        SAMPLE_RATE if b.len() == 12 => Ok(Some(f64::from_le_bytes(b[4..].try_into().unwrap()))),
        DISCONNECT => Err("the server is busy, or it closed the connection".into()),
        _ => Ok(None),
    }
}

/// The samples in a baseband packet: compression, sample type, scale, samples.
fn samples(b: &[u8]) -> Option<Vec<C32>> {
    let (kind, scale, d) = (b.get(2)?, f32::from_le_bytes(b.get(4..8)?.try_into().ok()?), &b[8..]);
    Some(match kind {
        0 => d.chunks_exact(2).map(|p| C32::new(f32::from(p[0] as i8), f32::from(p[1] as i8)) * (scale / 128.0)).collect(),
        1 => {
            let s = |b: &[u8]| f32::from(i16::from_le_bytes([b[0], b[1]]));
            d.chunks_exact(4).map(|p| C32::new(s(p), s(&p[2..])) * (scale / 32768.0)).collect()
        }
        2 => {
            let s = |b: &[u8]| f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            d.chunks_exact(8).map(|p| C32::new(s(p), s(&p[4..]))).collect()
        }
        _ => return None,
    })
}

impl SdrPp {
    pub fn open(o: &Options) -> Result<Self> {
        let mut s = connect(&o.address, 5259)?;
        let mut rate = 0.0;
        for _ in 0..50 {
            let (kind, b) = packet(&mut s).map_err(|e| format!("this is not an SDR++ server ({e})"))?;
            if let (COMMAND, Some(r)) = (kind, if kind == COMMAND { told(&b)? } else { None }) {
                rate = r;
                break;
            }
        }
        if !(1e4..1e9).contains(&rate) {
            return Err("the server did not give its sample rate. Select a receiver on the server".into());
        }
        send(&mut s, SAMPLE_TYPE, &[1])?;
        send(&mut s, COMPRESSION, &[1])?;
        send(&mut s, FREQUENCY, &o.hz.to_le_bytes())?;
        send(&mut s, START, &[])?;
        let (to, feed) = feed();
        let mut r = s.try_clone().map_err(|e| e.to_string())?;
        std::thread::spawn(move || {
            let why = loop {
                let (kind, b) = match packet(&mut r) {
                    Ok(p) => p,
                    Err(e) => break format!("the connection stopped ({e})"),
                };
                let x = match kind {
                    BASEBAND => samples(&b),
                    PACKED => ruzstd::decoding::StreamingDecoder::new(&b[..]).ok().and_then(|mut d| {
                        let mut v = vec![];
                        d.read_to_end(&mut v).ok()?;
                        samples(&v)
                    }),
                    COMMAND => match told(&b) {
                        Err(e) => break e,
                        Ok(Some(new)) if (new - rate).abs() > 1.0 => break "the server has a new sample rate. Connect again".into(),
                        _ => continue,
                    },
                    _ => continue,
                };
                let Some(x) = x else { break "the server sent a packet that is not correct".into() };
                if !to.send(x) {
                    return;
                }
            };
            *to.why.lock().unwrap() = why;
        });
        Ok(Self { s, feed, rate, centre: o.hz })
    }
}

impl Radio for SdrPp {
    fn name(&self) -> String {
        "SDR++ server".into()
    }
    fn rate(&self) -> f64 {
        self.rate
    }
    fn range(&self) -> (f64, f64) {
        (0.0, 10e9)
    }
    fn centre(&self) -> f64 {
        self.centre
    }
    fn tune(&mut self, hz: f64) -> Result<()> {
        send(&mut self.s, FREQUENCY, &hz.to_le_bytes())?;
        self.centre = hz;
        self.feed.moved(self.rate);
        Ok(())
    }
    fn read(&mut self, out: &mut Vec<C32>) -> Result<()> {
        self.feed.read(out)
    }
    /// The gain is in the menu of the server.
    fn controls(&self) -> Vec<Control> {
        vec![]
    }
    fn set(&mut self, _key: &str, _value: f64) -> Result<()> {
        Ok(())
    }
    fn lost(&self) -> u64 {
        self.feed.lost.load(Ordering::Relaxed)
    }
}

impl Drop for SdrPp {
    fn drop(&mut self) {
        let _ = send(&mut self.s, STOP, &[]);
        let _ = self.s.shutdown(std::net::Shutdown::Both);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Model;
    use std::net::TcpListener;

    fn options(model: Model, l: &TcpListener) -> Options {
        Options { model, hz: 7.1e6, address: l.local_addr().unwrap().to_string(), ..Default::default() }
    }

    #[test]
    fn rtl_tcp_gets_the_commands_and_gives_samples() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let o = options(Model::RtlTcp, &l);
        let server = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            // An R820T: HF needs direct sampling.
            s.write_all(b"RTL0\0\0\0\x05\0\0\0\x1d").unwrap();
            let mut got = vec![];
            while got.last().is_none_or(|c: &(u8, u32)| c.0 != 1) {
                let mut b = [0u8; 5];
                s.read_exact(&mut b).unwrap();
                got.push((b[0], u32::from_be_bytes(b[1..].try_into().unwrap())));
            }
            let _ = s.write_all(&vec![255u8; 65536 * 16]);
            got
        });
        let mut r = crate::open(&o).unwrap();
        let mut x = vec![];
        r.read(&mut x).unwrap();
        assert!((x[0].re - 0.996).abs() < 0.001);
        assert_eq!(server.join().unwrap(), [(2, 2_048_000), (3, 1), (4, 297), (9, 2), (1, 7_100_000)]);
        // The server is gone: an error, and no wait without an end.
        while r.read(&mut x).is_ok() {}
    }

    #[test]
    fn sdrpp_gives_samples_and_a_busy_server_is_an_error() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let o = options(Model::SdrPp, &l);
        let server = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            send(&mut s, SAMPLE_RATE, &768e3f64.to_le_bytes()).unwrap();
            let mut got = vec![];
            while got.last() != Some(&START) {
                got.push(word(&packet(&mut s).unwrap().1));
            }
            let mut b = vec![];
            [BASEBAND, 8 + 8 + 4].iter().for_each(|w| b.extend(w.to_le_bytes()));
            b.extend([0, 0, 1, 0]);
            b.extend(0.5f32.to_le_bytes());
            b.extend(16384i16.to_le_bytes());
            b.extend((-32768i16).to_le_bytes());
            s.write_all(&b).unwrap();
            let (mut s2, _) = l.accept().unwrap();
            send(&mut s2, DISCONNECT, &[]).unwrap();
            got
        });
        let mut r = crate::open(&o).unwrap();
        let mut x = vec![];
        r.read(&mut x).unwrap();
        assert_eq!((r.rate(), &x[..]), (768e3, &[C32::new(0.25, -0.5)][..]));
        assert!(crate::open(&o).err().unwrap().contains("busy"));
        assert_eq!(server.join().unwrap(), [SAMPLE_TYPE, COMPRESSION, FREQUENCY, START]);
    }
}
