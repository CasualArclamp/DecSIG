// made by CasualArclamp
//! The history of the decoded messages. It stays when the mode or the source changes, and
//! goes to a text file on this computer only.

use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// The window keeps this number of messages. The file keeps all.
const MOST: usize = 500;
/// Read this many bytes of the file at the start.
const TAIL: usize = 200_000;
/// A message with no new text for this time is complete, s.
const REST: f64 = 30.0;
const MARK: &str = "== ";

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    /// "2026-12-30 20:41:05 UTC  FT8  14074.000 kHz  source".
    pub head: String,
    pub text: String,
}

pub struct History {
    pub list: Vec<Message>,
    /// The message that comes in now.
    pub now: Option<Message>,
    file: Option<PathBuf>,
    last: f64,
    /// A file plays again and again: the same message counts one time.
    pub once: bool,
    /// The messages of this source start here in the list.
    from: usize,
    pub note: String,
}

pub fn folder() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        let home = || std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share"));
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(home)
    };
    base.map(|b| b.join("DecSIG"))
}

/// "2026-12-30 20:41:05 UTC" from the seconds since 1970.
pub fn utc(secs: u64) -> String {
    let (days, s) = ((secs / 86400) as i64, secs % 86400);
    // Civil date from a day count, in years that start in March.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02} UTC", s / 3600, s / 60 % 60, s % 60)
}

fn parse(s: &str) -> Vec<Message> {
    let mut out: Vec<Message> = vec![];
    for l in s.lines() {
        if let Some(h) = l.strip_prefix(MARK) {
            out.push(Message { head: h.into(), text: String::new() });
        } else if let Some(m) = out.last_mut() {
            m.text += l;
            m.text.push('\n');
        }
    }
    out.iter_mut().for_each(|m| m.text.truncate(m.text.trim_end().len()));
    out
}

impl History {
    /// `keep`: read and write the file.
    pub fn new(keep: bool) -> Self {
        let file = folder().filter(|_| keep).map(|f| f.join("messages.txt"));
        let old = file.as_ref().and_then(|f| std::fs::read(f).ok()).unwrap_or_default();
        let list = parse(&String::from_utf8_lossy(&old[old.len().saturating_sub(TAIL)..]));
        let from = list.len();
        Self { list, now: None, file, last: 0.0, once: false, from, note: String::new() }
    }

    pub fn path(&self) -> Option<&PathBuf> {
        self.file.as_ref()
    }

    /// A new source starts.
    pub fn source(&mut self, once: bool) {
        self.finish();
        (self.once, self.from) = (once, self.list.len());
    }

    fn open(&mut self, about: &str) -> &mut Message {
        self.now.get_or_insert_with(|| {
            let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
            Message { head: format!("{}  {about}", utc(secs)), text: String::new() }
        })
    }

    /// More text of this message. `about` gives the mode, the frequency and the source.
    pub fn add(&mut self, text: &str, about: &str, time: f64) {
        if self.now.is_none() && text.trim().is_empty() {
            return;
        }
        if self.now.is_some() && time - self.last > REST {
            self.finish();
        }
        self.last = time;
        self.open(about).text += text;
    }

    /// The full text of this message, when a later look can correct it.
    pub fn set(&mut self, text: &str, about: &str) {
        if !text.trim().is_empty() {
            let m = self.open(about);
            if m.text != text {
                m.text = text.into();
            }
        }
    }

    /// The message is complete: put it in the list and in the file.
    pub fn finish(&mut self) {
        let Some(mut m) = self.now.take() else { return };
        m.text = m.text.trim().replace('\r', "");
        // The date and the time are the first 23 characters.
        let same = |o: &Message| o.text == m.text && o.head.get(23..) == m.head.get(23..);
        if m.text.is_empty() || self.once && self.list[self.from.min(self.list.len())..].iter().any(same) {
            return;
        }
        if let Some(f) = &self.file {
            let write = || -> std::io::Result<()> {
                f.parent().map_or(Ok(()), std::fs::create_dir_all)?;
                let mut o = std::fs::OpenOptions::new().create(true).append(true).open(f)?;
                // A text line that looks like a head gets a space.
                let text = m.text.replace("\n==", "\n ==");
                writeln!(o, "{MARK}{}\n{}\n", m.head, text.strip_prefix(MARK).unwrap_or(&text))
            };
            self.note = write().err().map(|e| format!("The file is not written: {e}")).unwrap_or_default();
        }
        self.list.push(m);
        let extra = self.list.len().saturating_sub(MOST);
        self.list.drain(..extra);
        self.from = self.from.saturating_sub(extra);
    }

    pub fn text(&self) -> String {
        self.list.iter().chain(&self.now).map(|m| format!("{MARK}{}\n{}\n\n", m.head, m.text.trim())).collect()
    }
}

impl Drop for History {
    fn drop(&mut self) {
        self.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_date_is_correct() {
        assert_eq!(utc(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(utc(951_782_400), "2000-02-29 00:00:00 UTC");
        assert_eq!(utc(1_798_664_465), "2026-12-30 21:01:05 UTC");
        assert_eq!(utc(0).len(), 23);
    }

    #[test]
    fn messages_stay_and_repeats_go() {
        let mut h = History::new(false);
        h.source(true);
        h.add("  ", "FT8", 0.0);
        assert!(h.now.is_none());
        h.add("CQ ", "FT8", 1.0);
        h.add("TEST\n", "FT8", 2.0);
        h.finish();
        h.add("CQ TEST", "FT8", 3.0);
        h.finish();
        h.set("OLD", "RTTY");
        h.set("NEW", "RTTY");
        h.source(false);
        assert_eq!(h.list.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["CQ TEST", "NEW"]);
        // A long silent time starts a new message.
        h.add("A", "CW", 10.0);
        h.add("B", "CW", 50.0);
        h.finish();
        assert_eq!(h.list.len(), 4);
        assert_eq!(parse(&h.text()), h.list);
    }
}
