//! A printer by its address, on the network or USB alike, Brother or Zebra.
//!
//! How to use: `Printer::new("192.168.1.57")` or `Printer::new("usb:000H6Z560817")`, then
//! [`Printer::status`] ([`PrinterStatus`]: whether it's ready, what it has loaded), and
//! [`PrinterStatus::job_bytes`] for labels on a medium, sent with [`Printer::send_job`]. The
//! address is what a user types or [`crate::search`] gives. To keep an eye on a printer and
//! print from a GUI: [`crate::monitor`].
//!
//! Working principle: the address says the way: `usb:` and a serial is a USB printer
//! ([`crate::usb`], Brother or Zebra, its vendor says), anything else a Brother on the network
//! ([`crate::net`]: TCP 9100, status over SNMP). The status says the brand, and with it the job:
//! raster lines for a Brother, ZPL for a Zebra. Nothing is held open between calls, so a
//! printer that is switched off or unplugged in between costs only that call.

use crate::job::{self, Compression, Cut};
use crate::label::Bitmap;
use crate::media::{MediaError, Resolution};
use crate::zebra::{self, HostStatus};
use crate::{Brand, Media, PrinterError, Status, raster, usb};

/// How a job prints, for either brand: what doesn't apply to a printer is left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct JobOptions {
    /// Where a Brother cuts.
    pub cut: Cut,
    /// High: the labels are drawn at 600 dpi along the tape (a Brother model that has it).
    pub resolution: Resolution,
    /// A Zebra's darkness, speed and such; what is `None` keeps the printer's own.
    pub zebra: zebra::Settings,
}

/// What a printer says about itself, for either brand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrinterStatus {
    /// A Brother QL's status: model, errors, the medium loaded.
    Brother(Status),
    /// A Zebra's host status: problems, labels waiting, the label length it measured. It
    /// doesn't say which labels it has.
    Zebra(HostStatus),
}

impl PrinterStatus {
    /// Its brand.
    #[must_use]
    pub fn brand(&self) -> Brand {
        match self {
            Self::Brother(_) => Brand::Brother,
            Self::Zebra(_) => Brand::Zebra,
        }
    }

    /// Whether it can print now: no errors, media loaded.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        match self {
            Self::Brother(status) => status.is_ready(),
            Self::Zebra(status) => status.problems().is_empty(),
        }
    }

    /// What keeps it from printing, in words (`cover open`, `out of labels`).
    #[must_use]
    pub fn problems(&self) -> Vec<&'static str> {
        match self {
            Self::Brother(status) => status.error_names(),
            Self::Zebra(status) => status.problems(),
        }
    }

    /// Its model: `Brother QL-710W`, or `Zebra` (its status doesn't say which).
    #[must_use]
    pub fn model(&self) -> String {
        match self {
            Self::Brother(status) => format!("Brother {}", status.model),
            Self::Zebra(_) => "Zebra".to_owned(),
        }
    }

    /// Whether it prints in high resolution (600 dpi along the tape: a Brother model that has
    /// it).
    #[must_use]
    pub fn high_resolution(&self) -> bool {
        matches!(self, Self::Brother(status) if status.model.high_resolution())
    }

    /// The medium loaded, when it says: a Brother's. A Zebra can't tell: see
    /// [`Self::measured_length`] and [`Media::zebra_measured`].
    #[must_use]
    pub fn loaded_media(&self) -> Option<&'static Media> {
        match self {
            Self::Brother(status) => status.loaded_media(),
            Self::Zebra(_) => None,
        }
    }

    /// The label length a Zebra measured, in dots.
    #[must_use]
    pub fn measured_length(&self) -> Option<u32> {
        match self {
            Self::Brother(_) => None,
            Self::Zebra(status) => Some(status.label_length),
        }
    }

    /// The medium a label made for `media` prints on, when the printer can take it: `media`
    /// when loaded (a Zebra: any of its brand's, it can't tell), or with `wider_tape` any
    /// continuous tape at least as wide that a Brother has loaded (the label at its edge).
    #[must_use]
    pub fn takes(&self, media: &'static Media, wider_tape: bool) -> Option<&'static Media> {
        match self {
            Self::Zebra(_) => (media.brand == Brand::Zebra).then_some(media),
            Self::Brother(status) => {
                let loaded = status.loaded_media()?;
                let fits = wider_tape
                    && loaded.is_continuous()
                    && media.brand == Brand::Brother
                    && loaded.print_pins >= media.print_pins;
                (loaded == media || fits).then_some(loaded)
            }
        }
    }

    /// The medium loaded in words (`62 mm continuous`); a Zebra's: what it measured.
    #[must_use]
    pub fn media_description(&self) -> String {
        match self {
            Self::Brother(status) => status.media_description(),
            Self::Zebra(status) => {
                format!("labels {} mm long", status.label_length / 8)
            }
        }
    }

    /// The job for `pages` (label bitmaps, one label each) on `media`, as this printer takes
    /// it: raster lines for a Brother (at the options' resolution, cut as they say, compressed
    /// when the model takes it), ZPL for a Zebra (with the options' Zebra settings).
    ///
    /// # Errors
    ///
    /// A label doesn't fit the medium (a Brother's).
    pub fn job_bytes(
        &self,
        pages: &[Bitmap],
        media: &Media,
        options: &JobOptions,
    ) -> Result<Vec<u8>, MediaError> {
        let JobOptions {
            cut,
            resolution,
            zebra,
        } = *options;
        match self {
            Self::Zebra(_) => Ok(zebra::pages_bytes(pages, &zebra)),
            Self::Brother(status) => {
                let lines = pages
                    .iter()
                    .map(|page| raster::raster_lines_at(page, media, resolution))
                    .collect::<Result<Vec<_>, _>>()?;
                let lines: Vec<&[_]> = lines.iter().map(Vec::as_slice).collect();
                let compression = if status.model.compression() {
                    Compression::Tiff
                } else {
                    Compression::None
                };
                Ok(job::pages_bytes(
                    &lines,
                    media,
                    cut,
                    resolution,
                    compression,
                ))
            }
        }
    }
}

/// A printer by its address.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Printer {
    address: String,
}

impl Printer {
    /// The printer at `address`: a host name or IP address, or `usb:<serial>`.
    #[must_use]
    pub fn new(address: impl Into<String>) -> Self {
        Self {
            address: address.into().trim().to_owned(),
        }
    }

    /// Its address as given.
    #[must_use]
    pub fn address(&self) -> &str {
        &self.address
    }

    /// Whether it's on USB.
    #[must_use]
    pub fn is_usb(&self) -> bool {
        usb::is_usb(&self.address)
    }

    /// Its status: brand, model, errors, loaded media. A USB printer is asked as its brand
    /// wants; one on the network is a Brother (SNMP).
    ///
    /// # Errors
    ///
    /// The printer not answering (off, unplugged, no SNMP), or an invalid answer.
    pub fn status(&self) -> Result<PrinterStatus, PrinterError> {
        if self.is_usb() {
            match usb::brand(&self.address) {
                Some(Brand::Zebra) => usb::zebra_status(&self.address).map(PrinterStatus::Zebra),
                _ => usb::query_status(&self.address).map(PrinterStatus::Brother),
            }
        } else {
            #[cfg(feature = "net")]
            return crate::net::query_status(&self.address).map(PrinterStatus::Brother);
            #[cfg(not(feature = "net"))]
            return Err(self.no_network());
        }
    }

    /// Sends a job. Over USB it returns once the printer has printed it (an error it reports
    /// is the result); over the network once the printer has taken the bytes.
    ///
    /// # Errors
    ///
    /// The printer not reachable, or (USB) reporting an error.
    pub fn send_job(&self, job: &[u8]) -> Result<(), PrinterError> {
        if self.is_usb() {
            usb::send_job(&self.address, job)
        } else {
            #[cfg(feature = "net")]
            return crate::net::send_job(&self.address, job);
            #[cfg(not(feature = "net"))]
            return Err(self.no_network());
        }
    }

    /// Stops a job the printer still waits on. Only USB printers can be told so; on the
    /// network this does nothing (switch the printer off and on).
    ///
    /// # Errors
    ///
    /// The USB printer not plugged in.
    pub fn abort(&self) -> Result<(), PrinterError> {
        if self.is_usb() {
            usb::abort(&self.address)
        } else {
            Ok(())
        }
    }

    #[cfg(not(feature = "net"))]
    fn no_network(&self) -> PrinterError {
        PrinterError::Io(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            format!("{}: network printing is off (feature `net`)", self.address),
        ))
    }
}

impl std::fmt::Display for Printer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.address)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_says_the_way() {
        assert!(Printer::new("usb:000H6Z560817").is_usb());
        assert!(!Printer::new("192.168.1.57").is_usb());
        assert_eq!(Printer::new(" labelprinter \n").address(), "labelprinter");
    }

    #[test]
    fn abort_on_the_network_does_nothing() {
        assert!(Printer::new("192.0.2.1").abort().is_ok());
    }
}
