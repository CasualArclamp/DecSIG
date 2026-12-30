// made by CasualArclamp
//! The list of public KiwiSDRs. Many owners do not let apps connect, so the list shows
//! only the receivers that do.

use decdrm_kiwi::{DIRECTORY_URL, parse_directory};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

/// A receiver that lets apps connect.
#[derive(Clone, Debug, PartialEq)]
pub struct Receiver {
    pub address: String,
    pub name: String,
    pub location: String,
    pub free: u32,
    pub channels: u32,
    /// The receiver's own measurement of the HF bands, dB.
    pub snr: Option<i32>,
    pub bands_khz: Option<(f64, f64)>,
}

impl Receiver {
    pub fn covers(&self, khz: f64) -> bool {
        self.bands_khz.is_none_or(|(a, b)| (a..=b).contains(&khz))
    }
}

/// Receivers that are on the air and let apps connect, the best SNR first.
pub fn receivers(text: &str) -> Result<Vec<Receiver>, String> {
    let mut v: Vec<Receiver> = parse_directory(text)
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|e| e.online && e.allows_apps())
        .map(|e| Receiver {
            address: format!("{}:{}", e.address.host, e.address.port),
            free: e.free(),
            channels: e.users_max,
            snr: e.snr.map(|s| s.1),
            bands_khz: e.bands_khz,
            name: e.name,
            location: e.location,
        })
        .collect();
    v.sort_by_key(|r| (r.free == 0, std::cmp::Reverse(r.snr)));
    Ok(v)
}

/// Get the list from the public mirror of kiwisdr.com.
pub fn download() -> Result<Vec<Receiver>, String> {
    let rest = DIRECTORY_URL.strip_prefix("http://").ok_or("the address of the list is not http")?;
    let (host, path) = rest.split_once('/').ok_or("the address of the list has no file")?;
    let fail = |e: std::io::Error| format!("the list of KiwiSDRs: {e}");
    let wait = Duration::from_secs(15);
    let to = (host, 80).to_socket_addrs().map_err(fail)?.next().ok_or("the server of the list has no address")?;
    let mut s = TcpStream::connect_timeout(&to, wait).map_err(fail)?;
    s.set_read_timeout(Some(wait)).map_err(fail)?;
    write!(s, "GET /{path} HTTP/1.0\r\nHost: {host}\r\nUser-Agent: DecSIG\r\n\r\n").map_err(fail)?;
    let mut b = vec![];
    s.take(20_000_000).read_to_end(&mut b).map_err(fail)?;
    let text = String::from_utf8_lossy(&b);
    let (head, body) = text.split_once("\r\n\r\n").ok_or("the list of KiwiSDRs has no data")?;
    if head.split(' ').nth(1) != Some("200") {
        return Err(format!("the list of KiwiSDRs: {}", head.lines().next().unwrap_or("")));
    }
    receivers(body)
}

#[cfg(test)]
mod tests {
    #[test]
    fn shows_only_receivers_that_permit_apps() {
        let r = super::receivers(
            r#"var kiwisdr_com = [
            {"name":"A","url":"http://a.example:8073","status":"active","offline":"no","users":"1","users_max":"8","ext_api":"4","loc":"Japan","snr":"20,25"},
            {"name":"B","url":"http://b.example:8073","status":"active","offline":"no","users":"0","users_max":"8","ext_api":"0","loc":"Bern","snr":"30,35"},
            {"name":"C","url":"http://c.example:8073","status":"active","offline":"no","users":"4","users_max":"4","ext_api":"4","loc":"Perth","snr":"30,35"},
        ];"#,
        )
        .unwrap();
        assert_eq!(r.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["A", "C"]);
        assert_eq!(r[0].address, "a.example:8073");
    }
}
