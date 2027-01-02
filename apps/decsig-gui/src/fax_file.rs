// made by CasualArclamp
//! Save a weather fax as a PNG file.

use decsig_modes::fax::Page;
use std::io::{Error, Result};
use std::path::Path;
use std::sync::mpsc::{Receiver, channel};
use std::time::{SystemTime, UNIX_EPOCH};

/// A shorter picture does not replace the last one.
const SHORT: usize = 60;

#[derive(Default)]
pub struct FaxFile {
    /// The frequency and the time of the newest line.
    khz: Option<f64>,
    secs: u64,
    /// The last picture of a signal that is gone, with its file name.
    last: Option<(Page, String)>,
    answer: Option<Receiver<Option<Result<String>>>>,
    /// The result of the last save, and true for a fault.
    pub note: Option<(String, bool)>,
}

/// "WEFAX 2027-01-02 0935 UTC 20469.0 kHz.png". Windows does not permit a colon in a name.
fn name(secs: u64, khz: Option<f64>) -> String {
    let t = crate::history::utc(secs);
    let f = khz.map_or(String::new(), |k| format!(" {k:.1} kHz"));
    format!("WEFAX {} {}{} UTC{f}.png", &t[..10], &t[11..13], &t[14..16])
}

pub fn write(page: &Page, path: &Path) -> Result<()> {
    let (grey, [w, h]) = page.full();
    let mut e = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(path)?), w as u32, h as u32);
    e.set_color(png::ColorType::Grayscale);
    e.set_depth(png::BitDepth::Eight);
    let mut o = e.write_header().map_err(Error::other)?;
    o.write_image_data(&grey).map_err(Error::other)?;
    o.finish().map_err(Error::other)
}

impl FaxFile {
    /// A new line came in.
    pub fn line(&mut self, khz: Option<f64>) {
        self.khz = khz;
        self.secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    }

    /// The signal is gone. Its picture stays here until the next one.
    pub fn keep(&mut self, page: Page) {
        if page.len() >= SHORT {
            self.last = Some((page, name(self.secs, self.khz)));
        }
    }

    pub fn has_last(&self) -> bool {
        self.last.is_some()
    }

    /// The file window is open.
    pub fn busy(&self) -> bool {
        self.answer.is_some()
    }

    /// Ask for a file name and save this picture, or the last one. The reception continues.
    pub fn save(&mut self, page: &Page) {
        let (page, name) = match &self.last {
            Some((p, n)) if page.is_empty() => (p.clone(), n.clone()),
            _ => (page.clone(), name(self.secs, self.khz)),
        };
        let (tx, rx) = channel();
        (self.answer, self.note) = (Some(rx), None);
        std::thread::spawn(move || {
            let path = rfd::FileDialog::new().add_filter("PNG picture", &["png"]).set_file_name(name).save_file();
            let done = path.map(|p| {
                let p = if p.extension().is_some() { p } else { p.with_extension("png") };
                write(&page, &p).map(|()| p.file_name().unwrap_or_default().to_string_lossy().into_owned())
            });
            let _ = tx.send(done);
        });
    }

    pub fn look(&mut self) {
        use std::sync::mpsc::TryRecvError::Empty;
        let Some(rx) = &self.answer else { return };
        match rx.try_recv() {
            Err(Empty) => return,
            Ok(Some(Ok(n))) => self.note = Some((format!("Saved: {n}"), false)),
            Ok(Some(Err(e))) => self.note = Some((format!("Not saved: {e}"), true)),
            _ => {}
        }
        self.answer = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_has_the_full_picture() {
        let mut p = Page::default();
        (0..70).for_each(|k| p.push((0..900).map(|i| ((i / 4 + k) % 256) as u8).collect()));
        let path = std::env::temp_dir().join(format!("decsig-fax-{}.png", std::process::id()));
        write(&p, &path).unwrap();
        let mut r = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&path).unwrap())).read_info().unwrap();
        let mut b = vec![0; r.output_buffer_size().unwrap()];
        let i = r.next_frame(&mut b).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!((i.width, i.height, i.color_type), (1810, 70, png::ColorType::Grayscale));
        assert!(b == p.full().0);
    }

    #[test]
    fn the_last_picture_stays() {
        let mut f = FaxFile { khz: Some(20_469.04), secs: 1_798_664_465, ..Default::default() };
        let page = |n: usize| {
            let mut p = Page::default();
            (0..n).for_each(|_| p.push(vec![200; 900]));
            p
        };
        f.keep(page(10));
        assert!(!f.has_last());
        f.keep(page(300));
        f.keep(page(10));
        let (p, n) = f.last.unwrap();
        assert_eq!((p.len(), n.as_str()), (300, "WEFAX 2026-12-30 2101 UTC 20469.0 kHz.png"));
    }
}
