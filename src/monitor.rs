//! Keeping an eye on printers and printing on them, for a GUI: per printer a thread that asks
//! its status every few seconds and prints the jobs it is given, the GUI never waiting.
//!
//! How to use: `Link::start(address, wake)` per printer (`wake`: called when something
//! changed, to repaint); [`Link::state`] for what is known now ([`State`]: its
//! [`PrinterStatus`], model and name); [`Link::print`] queues a [`Job`] with a tag of the
//! app's own (which label it was, say), [`Link::results`] gives each tag back with its
//! [`Outcome`]. Problems come as [`Problem`], for the app to put in its own words.
//!
//! Working principle: right before a job the status is asked again, and the job is sent only
//! when the printer is ready and takes the job's medium ([`PrinterStatus::takes`]); else
//! [`Outcome::NotSent`], so the app may try another printer. Around a print no link asks for a
//! status: every request over USB keeps a Brother with USB until USB is quiet for a few
//! seconds, and meanwhile network jobs wait in it (one printer can be set on the network and
//! on USB). So a job stops the polling of every link and goes out at once; the polling stays
//! held until it has printed. Over USB the printer says when (both brands); the network
//! doesn't: the time the printer may still be with USB ([`USB_RELEASE`]) and the tape takes,
//! then until the printer is ready again ([`NOT_READY_MAX`] at most). A USB printer is first
//! looked for among the devices Windows has plugged in ([`usb::is_present`], no request to the
//! printer): unplugged is offline at once. A Brother on USB that also answers on the network
//! (the same serial) isn't asked over USB at all: its status is the network's (SNMP, from the
//! network card: it doesn't hold the printer). Only a job on its USB link reads the status
//! there, right before.

use std::fmt;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::label::Bitmap;
use crate::media::{MediaError, Resolution};
use crate::printer::JobOptions;
use crate::{Media, Printer, PrinterStatus, Status, net, usb};

/// How often the status is asked.
const POLL: Duration = Duration::from_secs(3);

/// How long a Brother stays with USB after the last request there (measured on the QL-710W:
/// within 6 s; a little more).
pub const USB_RELEASE: Duration = Duration::from_secs(7);

/// Polling held at most this long for one job (if something goes wrong on the way).
const JOB_HOLD_MAX: Duration = Duration::from_secs(180);

/// After a job, how long to wait at most for the printer to report ready.
pub const NOT_READY_MAX: Duration = Duration::from_secs(30);

/// Tape speed taken for a print time over the network: slower than the QL's 150 mm/s at its
/// fastest (HQ, cooling, the cut), so the estimate errs long.
const MM_PER_SECOND: f32 = 50.0;

/// The polling of every link: held while a job prints, and when USB was last asked.
struct Polling {
    held_until: Option<Instant>,
    last_usb: Option<Instant>,
}

static POLLING: Mutex<Polling> = Mutex::new(Polling {
    held_until: None,
    last_usb: None,
});

fn polling<T>(change: impl FnOnce(&mut Polling) -> T) -> Option<T> {
    POLLING.lock().ok().map(|mut polling| change(&mut polling))
}

/// Until when the polling is held, if it is.
fn held_until() -> Option<Instant> {
    polling(|polling| polling.held_until)
        .flatten()
        .filter(|until| *until > Instant::now())
}

/// How long a Brother may still be with USB (asked there less than [`USB_RELEASE`] ago): a
/// network job waits in it that long.
fn usb_release() -> Duration {
    polling(|polling| polling.last_usb)
        .flatten()
        .map_or(Duration::ZERO, |last| {
            (last + USB_RELEASE).saturating_duration_since(Instant::now())
        })
}

/// About how long `pages` (at `resolution`) take a Brother to print, cut and fed.
fn print_time(pages: &[Bitmap], resolution: Resolution) -> Duration {
    let lines_per_mm = match resolution {
        Resolution::Normal => 300.0 / 25.4,
        Resolution::High => 600.0 / 25.4,
    };
    let lines: u32 = pages.iter().map(Bitmap::height).sum();
    #[allow(clippy::cast_precision_loss)]
    let seconds = 2.0 + pages.len() as f32 + lines as f32 / lines_per_mm / MM_PER_SECOND;
    Duration::from_secs_f32(seconds)
}

/// What is known about a printer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Not asked yet.
    Checking,
    /// It answered.
    Online {
        /// Its status.
        status: PrinterStatus,
        /// Its model (`Brother QL-710W`, `Zebra`), when it says.
        model: Option<String>,
        /// Its own name (SNMP `sysName`: `LabelPrinter_2`), or `USB` on USB.
        name: Option<String>,
    },
    /// It didn't answer: why.
    Offline(String),
}

impl State {
    /// Its status, when it answered.
    #[must_use]
    pub fn status(&self) -> Option<&PrinterStatus> {
        match self {
            Self::Online { status, .. } => Some(status),
            _ => None,
        }
    }

    /// Whether it answered and can print.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.status().is_some_and(PrinterStatus::is_ready)
    }

    /// The name to call it by: its own name, its model, else `address`.
    #[must_use]
    pub fn printer_name(&self, address: &str) -> String {
        match self {
            Self::Online { name, model, .. } => name
                .clone()
                .or_else(|| model.clone())
                .unwrap_or_else(|| address.to_owned()),
            _ => address.to_owned(),
        }
    }
}

/// Labels to print, one job.
#[derive(Debug, Clone)]
pub struct Job {
    /// The labels, one bitmap each, drawn for [`Self::media`] at the options' resolution.
    pub pages: Vec<Bitmap>,
    /// The medium they are made for.
    pub media: &'static Media,
    /// Resolution, cut, a Zebra's darkness and speed.
    pub options: JobOptions,
    /// Any continuous tape at least as wide will do (the label at its edge).
    pub wider_tape: bool,
}

/// Why a job wasn't sent: nothing went out, another printer may take it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// It doesn't answer: why.
    NoAnswer(String),
    /// It reports these problems (`cover open`).
    NotReady(Vec<&'static str>),
    /// It has another medium loaded: this one, in words.
    OtherMedia(String),
    /// The job is in high resolution and the model doesn't print that.
    NoHighResolution,
    /// A label doesn't fit the medium.
    DoesNotFit(MediaError),
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAnswer(reason) => write!(f, "doesn't answer ({reason})"),
            Self::NotReady(problems) => write!(f, "reports {}", problems.join(", ")),
            Self::OtherMedia(loaded) => write!(f, "has {loaded} loaded"),
            Self::NoHighResolution => f.write_str("doesn't print in high resolution"),
            Self::DoesNotFit(error) => write!(f, "{error}"),
        }
    }
}

/// How a job ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Printed, on the printer with this name ([`State::printer_name`]).
    Printed(String),
    /// Nothing went out: another printer may take it.
    NotSent(Problem),
    /// Sent, and then it failed: maybe partly printed, so not to be sent again elsewhere.
    Failed(String),
}

/// A link to one printer. Its thread ends when the link is dropped.
pub struct Link<T> {
    address: String,
    state: Arc<Mutex<State>>,
    jobs: Sender<(Job, T)>,
    results: Receiver<(T, Outcome)>,
}

impl<T: Send + 'static> Link<T> {
    /// Starts asking the printer at `address` (as [`Printer::new`] takes it); `wake` is
    /// called when something changed.
    #[must_use]
    pub fn start(address: impl Into<String>, wake: impl Fn() + Send + 'static) -> Self {
        let address = Printer::new(address).address().to_owned();
        let state = Arc::new(Mutex::new(State::Checking));
        let (jobs, job_receiver) = mpsc::channel();
        let (result_sender, results) = mpsc::channel();
        let (worker_address, worker_state) = (address.clone(), Arc::clone(&state));
        std::thread::spawn(move || {
            worker(
                &worker_address,
                &worker_state,
                &job_receiver,
                &result_sender,
                &wake,
            );
        });
        Self {
            address,
            state,
            jobs,
            results,
        }
    }

    /// The printer's address.
    #[must_use]
    pub fn address(&self) -> &str {
        &self.address
    }

    /// The latest state.
    #[must_use]
    pub fn state(&self) -> State {
        self.state
            .lock()
            .map(|state| state.clone())
            .unwrap_or(State::Checking)
    }

    /// Queues `job`; its outcome comes back from [`Self::results`] with `tag`.
    pub fn print(&self, job: Job, tag: T) {
        // The worker only stops when the link is dropped, so the channel is open.
        let _ = self.jobs.send((job, tag));
    }

    /// How the jobs since the last call ended, each with its tag.
    #[must_use]
    pub fn results(&self) -> Vec<(T, Outcome)> {
        self.results.try_iter().collect()
    }
}

/// The network printers that answer: address, serial and latest status.
static ON_THE_NETWORK: Mutex<Vec<(String, String, Status)>> = Mutex::new(Vec::new());

/// The latest network status of USB printer `address`, when a link has found it answering on
/// the network too (the same serial).
#[must_use]
pub fn network_status(address: &str) -> Option<Status> {
    ON_THE_NETWORK
        .lock()
        .ok()?
        .iter()
        .find_map(|(_, serial, status)| usb::has_serial(address, serial).then(|| status.clone()))
}

/// Notes network printer `host`'s status (`None`: it doesn't answer); its serial is asked once.
fn note_network(host: &str, status: Option<&Status>) {
    let Ok(mut known) = ON_THE_NETWORK.lock() else {
        return;
    };
    let serial = known
        .iter()
        .find(|(known, ..)| known == host)
        .map(|(_, serial, _)| serial.clone());
    known.retain(|(known, ..)| known != host);
    let Some(status) = status else {
        return;
    };
    drop(known);
    let serial = serial.or_else(|| net::query_serial(host).ok().flatten());
    if let (Some(serial), Ok(mut known)) = (serial, ON_THE_NETWORK.lock()) {
        known.push((host.to_owned(), serial, status.clone()));
    }
}

/// The state for polling: a USB printer that answers on the network from there.
fn poll_state(address: &str) -> State {
    if usb::is_usb(address) && !usb::is_present(address) {
        return State::Offline("not plugged in".to_owned());
    }
    if usb::is_usb(address)
        && let Some(status) = network_status(address)
    {
        return State::Online {
            model: Some(format!("Brother {}", status.model)),
            name: Some("USB".to_owned()),
            status: PrinterStatus::Brother(status),
        };
    }
    read_state(address)
}

/// The state, asked of the printer itself.
fn read_state(address: &str) -> State {
    if usb::is_usb(address) {
        let state = read_usb_state(address);
        polling(|polling| polling.last_usb = Some(Instant::now()));
        return state;
    }
    match net::query_status(address) {
        Ok(status) => {
            note_network(address, Some(&status));
            State::Online {
                status: PrinterStatus::Brother(status),
                model: net::query_model_name(address).ok(),
                name: net::query_name(address).ok().flatten(),
            }
        }
        Err(error) => {
            note_network(address, None);
            State::Offline(error.to_string())
        }
    }
}

/// The models of the Zebras on USB, asked once each: address and model.
static ZEBRA_MODELS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// The model of the Zebra on USB at `address` (`Zebra GK420t`), asked the first time;
/// `Zebra` when it doesn't say.
#[must_use]
pub fn zebra_model(address: &str) -> String {
    let known = ZEBRA_MODELS.lock().ok().and_then(|models| {
        models
            .iter()
            .find(|(known, _)| known == address)
            .map(|(_, model)| model.clone())
    });
    if let Some(model) = known {
        return model;
    }
    match usb::zebra_model(address) {
        Ok(model) => {
            if let Ok(mut models) = ZEBRA_MODELS.lock() {
                models.push((address.to_owned(), model.clone()));
            }
            model
        }
        Err(_) => "Zebra".to_owned(),
    }
}

/// On USB the status is all there is: the model from it (a Zebra's asked once), "USB" as its
/// name.
fn read_usb_state(address: &str) -> State {
    if !usb::is_present(address) {
        return State::Offline("not plugged in".to_owned());
    }
    match Printer::new(address).status() {
        Ok(status) => State::Online {
            model: Some(match &status {
                PrinterStatus::Zebra(_) => zebra_model(address),
                PrinterStatus::Brother(_) => status.model(),
            }),
            name: Some("USB".to_owned()),
            status,
        },
        Err(error) => State::Offline(error.to_string()),
    }
}

/// Sends `job` if the printer in state `fresh` takes it; how long it may still print after.
fn send(address: &str, job: &Job, fresh: &State) -> Result<Duration, Outcome> {
    let status = match fresh {
        State::Online { status, .. } => status,
        State::Offline(reason) => return Err(Outcome::NotSent(Problem::NoAnswer(reason.clone()))),
        State::Checking => {
            return Err(Outcome::NotSent(Problem::NoAnswer(
                "not asked yet".to_owned(),
            )));
        }
    };
    if !status.is_ready() {
        return Err(Outcome::NotSent(Problem::NotReady(status.problems())));
    }
    let Some(media) = status.takes(job.media, job.wider_tape) else {
        return Err(Outcome::NotSent(Problem::OtherMedia(
            status.media_description(),
        )));
    };
    if job.options.resolution == Resolution::High && !status.high_resolution() {
        return Err(Outcome::NotSent(Problem::NoHighResolution));
    }
    let bytes = status
        .job_bytes(&job.pages, media, &job.options)
        .map_err(|error| Outcome::NotSent(Problem::DoesNotFit(error)))?;
    // Over USB the printer says when it's done; the network doesn't.
    let printing = if usb::is_usb(address) {
        usb::send_job(address, &bytes).map(|()| Duration::ZERO)
    } else {
        net::send_job(address, &bytes)
            .map(|()| usb_release() + print_time(&job.pages, job.options.resolution))
    };
    printing.map_err(|error| Outcome::Failed(error.to_string()))
}

fn worker<T>(
    address: &str,
    state: &Mutex<State>,
    jobs: &Receiver<(Job, T)>,
    results: &Sender<(T, Outcome)>,
    wake: &dyn Fn(),
) {
    let publish = |new: State| {
        if let Ok(mut current) = state.lock() {
            *current = new;
        }
        wake();
    };
    let mut next_poll = Instant::now();
    // After this link's job: until when to wait for the printer to be ready again.
    let mut ready_by: Option<Instant> = None;

    loop {
        // Held: look again shortly (the hold ends when the jobs have printed). This link's
        // jobs: then until the printer is ready, holding the others a little longer each time.
        let wait = if held_until().is_some() {
            Duration::from_millis(500)
        } else if let Some(deadline) = ready_by {
            let now = poll_state(address);
            let ready = now.is_ready();
            publish(now);
            if ready || Instant::now() > deadline {
                ready_by = None;
                polling(|polling| polling.held_until = None);
            } else {
                polling(|polling| polling.held_until = Some(Instant::now() + POLL));
            }
            next_poll = Instant::now() + POLL;
            Duration::from_millis(500)
        } else {
            if Instant::now() >= next_poll {
                publish(poll_state(address));
                next_poll = Instant::now() + POLL;
            }
            next_poll.saturating_duration_since(Instant::now())
        };
        let (job, tag) = match jobs.recv_timeout(wait) {
            Ok(job) => job,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };

        // No link asks anything until this job has printed (after the ones before it).
        let before = held_until();
        polling(|polling| polling.held_until = Some(Instant::now() + JOB_HOLD_MAX));
        // The medium right before printing, not from a status seconds ago.
        let fresh = read_state(address);
        let sent = send(address, &job, &fresh);
        let outcome = match &sent {
            Ok(_) => Outcome::Printed(fresh.printer_name(address)),
            Err(outcome) => outcome.clone(),
        };
        publish(fresh);
        if results.send((tag, outcome)).is_err() {
            polling(|polling| polling.held_until = before);
            return;
        }
        wake();

        // Printed: hold the polling for the time it takes (after what still prints), then
        // look whether the printer is ready. Not sent: as it was.
        let until = match sent {
            Ok(printing) => {
                let printed = before.unwrap_or_else(Instant::now).max(Instant::now()) + printing;
                ready_by = Some(printed + NOT_READY_MAX);
                Some(printed)
            }
            Err(_) => before,
        };
        polling(|polling| polling.held_until = until);
        next_poll = Instant::now() + POLL;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_for_an_unplugged_printer_is_not_sent() {
        let link = Link::start("usb:NOSUCHPRINTER", || {});
        let media = Media::by_id("62").unwrap();
        let job = Job {
            pages: vec![Bitmap::new(696, 100)],
            media,
            options: JobOptions::default(),
            wider_tape: false,
        };
        link.print(job, 7);
        let deadline = Instant::now() + Duration::from_secs(5);
        let results = loop {
            let results = link.results();
            if !results.is_empty() || Instant::now() > deadline {
                break results;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(
            matches!(
                results.as_slice(),
                [(7, Outcome::NotSent(Problem::NoAnswer(_)))]
            ),
            "{results:?}"
        );
        assert!(matches!(link.state(), State::Offline(_)));
    }

    #[test]
    fn print_time_counts_the_lines() {
        let page = Bitmap::new(696, 1181); // 100 mm
        let normal = print_time(std::slice::from_ref(&page), Resolution::Normal);
        assert!((normal.as_secs_f32() - 5.0).abs() < 0.01, "{normal:?}");
    }
}
