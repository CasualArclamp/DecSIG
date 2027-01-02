// made by CasualArclamp
//! The DecSIG window.
//!
//! decsig-gui [FILE] [--kiwi HOST:PORT --khz F] [--radio NAME --khz F --rate SPS --span HZ --address HOST:PORT --file FIRMWARE --converter MHZ] [--card NAME --feed audio|right|iq|qi] [--iq | --audio] [--shot FILE.png --after S] [--receivers] [--monitor VOLUME] [--size W,H] [--picture FILE.png] [--code strings|ascii|ita2|...]
#![cfg_attr(windows, windows_subsystem = "windows")]

/// The tests use many large blocks of memory for a short time. The allocator of the system
/// is slow with them.
#[global_allocator]
static MEMORY: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod aircraft;
mod app;
mod bands;
mod coast;
mod fax_file;
mod freq_display;
mod history;
mod look;
mod looks;
mod network;
mod radio_panel;
mod select;
mod views;

use decsig_dsp::file::Kind;
use decsig_engine::card::Feed;
use decsig_engine::live::{Source, radio};
use eframe::egui;

fn main() -> eframe::Result {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    if a.iter().any(|v| v == "--version") {
        println!("decsig-gui {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let mut value = |f: &str| {
        let i = a.iter().position(|v| v == f)?;
        a.remove(i);
        (i < a.len()).then(|| a.remove(i))
    };
    let kiwi = value("--kiwi");
    let khz = value("--khz").and_then(|v| v.parse().ok());
    let card = value("--card");
    let feed = value("--feed").and_then(|v| Feed::parse(&v)).unwrap_or_default();
    let mut number = |f: &str| value(f).and_then(|v| v.parse::<f64>().ok());
    let (rate, span, converter) =
        (number("--rate").unwrap_or(0.0), number("--span").unwrap_or(48e3), number("--converter").unwrap_or(0.0) * 1e6);
    let (address, file) = (value("--address").unwrap_or_default(), value("--file").map(Into::into));
    let radio = value("--radio").and_then(|v| radio::Model::parse(&v)).map(|model| Source::Radio {
        options: radio::Options { model, hz: khz.unwrap_or(8957.0) * 1000.0, rate, address, file, converter },
        span,
    });
    let shot = value("--shot");
    let show = value("--code").and_then(|v| app::Show::parse(&v));
    let after: f64 = value("--after").and_then(|v| v.parse().ok()).unwrap_or(10.0);
    let size = value("--size").and_then(|v| {
        let (w, h) = v.split_once(',')?;
        Some([w.parse().ok()?, h.parse().ok()?])
    });
    // Test drags, "X0,Y0,X1,Y1" with ";" between them. "+" at the end keeps the button down.
    let drags = value("--drag").unwrap_or_default();
    let monitor = value("--monitor").and_then(|v| v.parse().ok());
    let picture = value("--picture").map(Into::into);
    let from = value("--drag-at").and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let moving = a.iter().any(|v| v == "--moving");
    let right = a.iter().any(|v| v == "--right");
    let history = a.iter().any(|v| v == "--history");
    let about = a.iter().any(|v| v == "--about");
    let list = a.iter().any(|v| v == "--receivers");
    let kind = if a.iter().any(|v| v == "--iq") {
        Kind::Iq
    } else if a.iter().any(|v| v == "--audio") {
        Kind::Audio
    } else {
        Kind::Auto
    };
    let given = match (kiwi, card, a.iter().find(|v| !v.starts_with("--"))) {
        (_, Some(name), _) => Some(Source::Card { name, feed, khz }),
        (Some(address), None, _) => Some(Source::Kiwi { address, khz: khz.unwrap_or(8453.0) }),
        (None, None, Some(f)) => Some(Source::File { path: f.into(), kind, again: true }),
        _ => None,
    };
    let source = radio.or(given);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("DecSIG")
            .with_app_id("decsig")
            .with_inner_size(size.unwrap_or([1280.0, 800.0]))
            .with_min_inner_size([960.0, 620.0]),
        ..Default::default()
    };
    eframe::run_native(
        "DecSIG",
        options,
        Box::new(move |cc| {
            let app = app::App::new(cc, source, shot.map(|s| (s.into(), after)), show);
            let app = if history { app.history() } else { app };
            let mut app = app;
            app.test_drop = !drags.ends_with('+');
            app.test_right = right;
            app.test_from = from;
            app.test_picture = picture;
            app.moving = moving;
            for d in drags.trim_end_matches('+').split(';') {
                let v: Vec<f32> = d.split(',').filter_map(|v| v.parse().ok()).collect();
                if let [a, b, c, d] = v[..] {
                    app.test_drags.push((egui::pos2(a, b), egui::pos2(c, d)));
                }
            }
            let app = if let Some(v) = monitor { app.monitor(v) } else { app };
            let app = if about { app.about() } else { app };
            Ok(Box::new(if list { app.receivers() } else { app }))
        }),
    )
}
