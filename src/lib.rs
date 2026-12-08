//! Label printers: Brother QL (QL-710W, 720NW, 800, 810W, 820NWB) and Zebra (ZPL: GK420t).
//! Labels drawn as bitmaps, turned into the printer's job (raster lines or ZPL) and printed over
//! the network (TCP 9100) or USB (Windows, without the maker's driver), with the printer's
//! status; for apps, printers watched and searched for.
//!
//! - [`label`]: labels as 1-bit bitmaps: [`label::Bitmap`], [`label::TextLabel`], typefaces.
//! - [`media`]: every tape and label size, with its print area on the head.
//! - [`raster`]: a bitmap as raster lines for the 720-pin head; PackBits.
//! - [`job`]: the command stream of a print job (pages, cutting, resolution, compression).
//! - [`commands`]: command codes and parameter blocks.
//! - [`status`]: the 32-byte status block (model, errors, loaded media).
//! - [`net`]: sending a job over TCP 9100; status, model, name and serial over SNMP; searching
//!   the network for printers.
//! - [`usb`]: the same on USB, addressed as `usb:<serial>`.
//! - [`Printer`]: a printer by its address, network or USB alike: status ([`PrinterStatus`],
//!   either brand), the job for labels on a medium, send it, abort.
//! - [`monitor`]: for a GUI: per printer a thread that keeps its status and prints jobs, with
//!   the outcome back.
//! - [`search`]: the printers on USB and the network, in one list.
//! - [`zebra`]: the same label bitmaps as a ZPL job for Zebra printers (GK420t); their host
//!   status. On USB too ([`usb`]).
//!
//! Checked against Brother's "Raster Command Reference" for these models (in `doc/`).

pub mod commands;
pub mod job;
pub mod label;
pub mod media;
#[cfg(feature = "net")]
pub mod monitor;
#[cfg(feature = "net")]
pub mod net;
pub mod printer;
pub mod raster;
#[cfg(feature = "net")]
pub mod search;
pub mod status;
pub mod usb;
pub mod zebra;

pub use media::{Media, MediaShape};
pub use printer::{JobOptions, Printer, PrinterStatus};
pub use status::{MediaKind, Model, Status};

/// Who made a printer: which jobs it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Brand {
    /// Brother QL: raster jobs ([`job`]).
    Brother,
    /// Zebra: ZPL ([`zebra`]).
    Zebra,
}

/// Errors talking to a printer.
#[derive(Debug)]
pub enum PrinterError {
    /// The network or the USB device failed.
    Io(std::io::Error),
    /// The printer didn't answer the SNMP request.
    Snmp,
    /// The status block had the wrong size.
    InvalidStatus(usize),
}

impl std::fmt::Display for PrinterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Snmp => f.write_str("no SNMP answer from the printer"),
            Self::InvalidStatus(size) => {
                write!(f, "the printer sent an invalid status ({size} bytes)")
            }
        }
    }
}

impl std::error::Error for PrinterError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for PrinterError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}
