// made by CasualArclamp
//! What the USB receivers share. From DecDAB (same author):
//! waiting on an `nusb` future with a timeout, and the bulk reader thread that
//! keeps transfers queued and hands the buffers to the consumer.

use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::Thread;
use std::time::{Duration, Instant};

use nusb::transfer::{Queue, RequestBuffer};

/// How often the reader looks at its stop flag while waiting for data.
const POLL: Duration = Duration::from_millis(100);
/// Polls without a completed transfer before the reader gives up.
const STALL_POLLS: u32 = 50;

/// Wakes a thread parked in [`block_on_timeout`].
struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Wait for a future on this thread, for at most `timeout`. Rust note: nusb
/// hands out `Future`s, and a future does nothing until it is polled with a
/// `Waker` that says how to wake the poller; this one unparks the thread.
/// (`futures_lite::block_on`, as the HackRF driver uses, cannot give up.)
/// The future is dropped on a timeout, which cancels the transfer.
pub fn block_on_timeout<F: Future>(fut: F, timeout: Duration) -> Option<F::Output> {
    let mut fut = std::pin::pin!(fut);
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let deadline = Instant::now() + timeout;
    loop {
        if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
            return Some(v);
        }
        let left = deadline.checked_duration_since(Instant::now())?;
        std::thread::park_timeout(left);
    }
}

/// Wait for the queue's next transfer to complete, for at most `timeout`.
/// `Queue::poll_next` panics with nothing pending, so there must be.
fn next_complete(queue: &mut Queue<RequestBuffer>, timeout: Duration) -> Option<nusb::transfer::Completion<Vec<u8>>> {
    block_on_timeout(queue.next_complete(), timeout)
}

/// What the reader thread needs.
pub struct BulkReader {
    pub interface: nusb::Interface,
    pub endpoint: u8,
    /// Bulk transfers kept queued, and the size of each.
    pub in_flight: usize,
    pub transfer: usize,
    pub tx: SyncSender<Vec<u8>>,
    /// Buffers the consumer is done with, to be used again.
    pub recycled: Receiver<Vec<u8>>,
    pub stop: Arc<AtomicBool>,
    pub overflows: Arc<AtomicU64>,
    /// The reason of a stop.
    pub why: Arc<Mutex<String>>,
}

impl BulkReader {
    /// Run until stopped, the consumer goes, or the radio stops delivering:
    /// keeps the transfers in flight and hands each completed one on. If the
    /// consumer falls behind, whole buffers are dropped and counted rather
    /// than stalling the USB side. Cancels its transfers on the way out.
    pub fn run(self) {
        let mut queue = self.interface.bulk_in_queue(self.endpoint);
        // Buffers that were dropped for want of room in the channel come back
        // here.
        let mut spare: Vec<Vec<u8>> = Vec::new();
        for _ in 0..self.in_flight {
            queue.submit(RequestBuffer::new(self.transfer));
        }
        let mut idle = 0;
        while !self.stop.load(Ordering::Relaxed) {
            let Some(done) = next_complete(&mut queue, POLL) else {
                idle += 1;
                if idle >= STALL_POLLS {
                    *self.why.lock().unwrap() = "it gives no samples".into();
                    break;
                }
                continue;
            };
            idle = 0;
            if let Err(e) = done.status {
                *self.why.lock().unwrap() = format!("the USB read failed: {e}");
                break;
            }
            // The next transfer goes in before this one is handed on, so the
            // radio never waits.
            let fresh = self.recycled.try_recv().ok().or_else(|| spare.pop());
            queue.submit(RequestBuffer::reuse(fresh.unwrap_or_default(), self.transfer));
            match self.tx.try_send(done.data) {
                Ok(()) => {}
                Err(TrySendError::Full(b)) => {
                    self.overflows.fetch_add(1, Ordering::Relaxed);
                    spare.push(b);
                }
                Err(TrySendError::Disconnected(_)) => break,
            }
        }
        // Cancelled transfers still come back through the queue.
        queue.cancel_all();
        while queue.pending() > 0 {
            if next_complete(&mut queue, Duration::from_millis(500)).is_none() {
                break;
            }
        }
    }
}

/// The bulk stream of one receiver.
pub struct Stream {
    rx: std::sync::mpsc::Receiver<Vec<u8>>,
    back: std::sync::mpsc::Sender<Vec<u8>>,
    stop: Arc<AtomicBool>,
    lost: Arc<AtomicU64>,
    why: Arc<Mutex<String>>,
    thread: Option<std::thread::JoinHandle<()>>,
    in_flight: usize,
    skip: usize,
}

impl Stream {
    pub fn start(interface: &nusb::Interface, endpoint: u8, in_flight: usize, transfer: usize, queue: usize) -> Self {
        let (tx, rx) = std::sync::mpsc::sync_channel(queue);
        let (back, recycled) = std::sync::mpsc::channel();
        let (stop, lost, why) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)), Arc::new(Mutex::new(String::new())));
        let r = BulkReader {
            interface: interface.clone(),
            endpoint,
            in_flight,
            transfer,
            tx,
            recycled,
            stop: stop.clone(),
            overflows: lost.clone(),
            why: why.clone(),
        };
        let thread = Some(std::thread::spawn(move || r.run()));
        Self { rx, back, stop, lost, why, thread, in_flight, skip: 0 }
    }

    /// No stream yet.
    pub fn none() -> Self {
        let (rx, back) = (std::sync::mpsc::sync_channel(1).1, std::sync::mpsc::channel().0);
        let (stop, lost, why) = Default::default();
        Self { rx, back, stop, lost, why, thread: None, in_flight: 0, skip: 0 }
    }

    /// The next buffer.
    pub fn read(&mut self, f: impl FnOnce(&[u8])) -> Result<(), String> {
        loop {
            match self.rx.recv_timeout(Duration::from_secs(6)) {
                Ok(b) if self.skip > 0 => {
                    self.skip -= 1;
                    let _ = self.back.send(b);
                }
                Ok(b) => {
                    f(&b);
                    let _ = self.back.send(b);
                    return Ok(());
                }
                Err(_) => {
                    let w = self.why.lock().unwrap().clone();
                    return Err(if w.is_empty() { "it gives no samples".into() } else { w });
                }
            }
        }
    }

    /// The receiver has a new frequency: the buffers in the queue and on the bus are old.
    pub fn moved(&mut self) {
        while let Ok(b) = self.rx.try_recv() {
            let _ = self.back.send(b);
        }
        self.skip = self.in_flight + 1;
    }

    pub fn lost(&self) -> u64 {
        self.lost.load(Ordering::Relaxed)
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        while self.rx.try_recv().is_ok() {}
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Vendor requests to the device.
#[derive(Clone)]
pub struct Vendor {
    pub i: nusb::Interface,
    pub timeout: Duration,
}

impl Vendor {
    pub fn out(&self, request: u8, value: u16, index: u16, data: &[u8]) -> Result<(), String> {
        use nusb::transfer::{ControlOut, ControlType, Recipient};
        let c = ControlOut { control_type: ControlType::Vendor, recipient: Recipient::Device, request, value, index, data };
        block_on_timeout(self.i.control_out(c), self.timeout)
            .ok_or("a control transfer had no answer")?
            .into_result()
            .map(|_| ())
            .map_err(|e| format!("request {request:#x}: {e}"))
    }

    pub fn get(&self, request: u8, value: u16, index: u16, length: u16) -> Result<Vec<u8>, String> {
        use nusb::transfer::{ControlIn, ControlType, Recipient};
        let c = ControlIn { control_type: ControlType::Vendor, recipient: Recipient::Device, request, value, index, length };
        block_on_timeout(self.i.control_in(c), self.timeout)
            .ok_or("a control transfer had no answer")?
            .into_result()
            .map_err(|e| format!("request {request:#x}: {e}"))
    }
}

/// Open the first USB device with one of the IDs, and claim interface 0.
pub fn claim(name: &str, want: impl Fn(u16, u16) -> bool) -> Result<(nusb::DeviceInfo, nusb::Interface), String> {
    let driver = if cfg!(windows) { "Install the WinUSB driver for it with Zadig." } else { "Install the udev rules for it." };
    let info = nusb::list_devices()
        .map_err(|e| e.to_string())?
        .find(|d| want(d.vendor_id(), d.product_id()))
        .ok_or_else(|| format!("no {name} is connected"))?;
    let open = || info.open()?.detach_and_claim_interface(0);
    let i = open().map_err(|e| format!("cannot open the {name} ({e}). Close other programs that use it. {driver}"))?;
    Ok((info, i))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_future_that_never_finishes_times_out() {
        let t0 = Instant::now();
        assert!(block_on_timeout(std::future::pending::<()>(), Duration::from_millis(50)).is_none());
        assert!(t0.elapsed() < Duration::from_secs(1));
        assert_eq!(block_on_timeout(std::future::ready(7), Duration::from_secs(1)), Some(7));
    }
}
