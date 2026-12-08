//! Brother QL and Zebra printers on USB, without Brother's driver ([`device`], Windows only).
//!
//! How to use: [`find_all`] lists them with their address (`usb:000H6Z560817`, the serial)
//! and brand, [`find`] the Brothers alone; [`send_job`] and [`abort`] take that address, as
//! `net` takes a host, and speak to the printer as its brand wants. Status: [`query_status`]
//! for a Brother, [`zebra_status`] for a Zebra. [`is_usb`] tells USB and network apart.
//!
//! Working principle: the address names the printer by its USB serial, so it stays the same on
//! another USB port; each call finds the printer again and opens it for the moment. The job
//! bytes and the status are the same as over the network. A printer whose USB device has
//! another driver (WinUSB or libusb0 from Zadig) isn't seen: it needs Windows' "USB Printing
//! Support", which Windows picks by itself.

#[cfg(windows)]
pub mod device;

use crate::zebra::HostStatus;
use crate::{Brand, PrinterError, Status};

/// The address prefix of a USB printer.
const PREFIX: &str = "usb:";

/// A printer on USB.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Its address: `usb:` and its serial.
    pub address: String,
    /// Who made it.
    pub brand: Brand,
    /// USB product id (`2043`h: QL-710W; `0081`h: GK420t).
    pub product_id: u16,
}

/// Whether `address` is a USB printer's.
#[must_use]
pub fn is_usb(address: &str) -> bool {
    address.starts_with(PREFIX)
}

/// The Brother and Zebra printers on USB.
#[must_use]
pub fn find_all() -> Vec<Found> {
    #[cfg(windows)]
    {
        device::find()
            .into_iter()
            .map(|printer| Found {
                address: format!("{PREFIX}{}", printer.serial),
                brand: printer.brand,
                product_id: printer.product_id,
            })
            .collect()
    }
    #[cfg(not(windows))]
    Vec::new()
}

/// The Brother printers on USB.
#[must_use]
pub fn find() -> Vec<Found> {
    find_all()
        .into_iter()
        .filter(|found| found.brand == Brand::Brother)
        .collect()
}

/// The brand of the USB printer at `address`; `None` when it isn't plugged in.
#[must_use]
pub fn brand(address: &str) -> Option<Brand> {
    find_all()
        .into_iter()
        .find(|found| found.address.eq_ignore_ascii_case(address))
        .map(|found| found.brand)
}

/// Whether the USB printer at `address` is plugged in. Asks Windows, not the printer (no USB
/// traffic, so it doesn't hold the printer to USB): cheap enough to poll.
#[must_use]
pub fn is_present(address: &str) -> bool {
    is_usb(address)
        && find_all()
            .iter()
            .any(|found| found.address.eq_ignore_ascii_case(address))
}

/// The status of the Brother on USB at `address`.
pub fn query_status(address: &str) -> Result<Status, PrinterError> {
    #[cfg(windows)]
    {
        let status = open_brand(address, Brand::Brother)?.status()?;
        Status::try_from(status.as_slice())
    }
    #[cfg(not(windows))]
    Err(not_here(address))
}

/// The host status of the Zebra on USB at `address`.
pub fn zebra_status(address: &str) -> Result<HostStatus, PrinterError> {
    #[cfg(windows)]
    {
        Ok(open_brand(address, Brand::Zebra)?.host_status()?)
    }
    #[cfg(not(windows))]
    Err(not_here(address))
}

/// The model of the Zebra on USB at `address` (`Zebra GK420t`).
pub fn zebra_model(address: &str) -> Result<String, PrinterError> {
    #[cfg(windows)]
    {
        Ok(open_brand(address, Brand::Zebra)?.zebra_model()?)
    }
    #[cfg(not(windows))]
    Err(not_here(address))
}

/// Sends a job to the USB printer at `address` (a raster job to a Brother, ZPL to a Zebra)
/// and waits until it has printed it; an error it reports is the result.
pub fn send_job(address: &str, job: &[u8]) -> Result<(), PrinterError> {
    #[cfg(windows)]
    {
        // A long label in high resolution takes a while.
        let wait = std::time::Duration::from_secs(60);
        let (mut connection, brand) = open(address)?;
        if brand == Brand::Zebra {
            connection.print_zpl(job, wait)?;
            return Ok(());
        }
        let last = connection.print(job, wait)?;
        let status = Status::try_from(last.as_slice())?;
        if last[18] == device::STATUS_ERROR || status.errors != 0 {
            return Err(PrinterError::Io(std::io::Error::other(format!(
                "the printer reports {}",
                status.error_names().join(", ")
            ))));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = job;
        Err(not_here(address))
    }
}

/// Stops a job the USB printer at `address` still waits on (it shows "printing" and takes no
/// new job).
pub fn abort(address: &str) -> Result<(), PrinterError> {
    #[cfg(windows)]
    {
        let (mut connection, brand) = open(address)?;
        match brand {
            Brand::Brother => connection.abort(),
            Brand::Zebra => connection.write(crate::zebra::CANCEL_ALL)?,
        }
        Ok(())
    }
    #[cfg(not(windows))]
    Err(not_here(address))
}

/// Whether the printer at USB `address` has the serial `serial` (as the network gives it:
/// USB pads it with zeros, `000H6Z560817` is `H6Z560817`).
#[must_use]
pub fn has_serial(address: &str, serial: &str) -> bool {
    let usb = address.strip_prefix(PREFIX).unwrap_or(address);
    let bare = |serial: &str| serial.trim().trim_start_matches('0').to_ascii_uppercase();
    !bare(serial).is_empty() && bare(usb) == bare(serial)
}

/// The printer at `address`, opened, and its brand.
#[cfg(windows)]
fn open(address: &str) -> Result<(device::Connection, Brand), PrinterError> {
    let serial = address.strip_prefix(PREFIX).unwrap_or(address);
    let printer = device::find()
        .into_iter()
        .find(|printer| printer.serial.eq_ignore_ascii_case(serial))
        .ok_or_else(|| not_here(address))?;
    Ok((device::Connection::open(&printer.path)?, printer.brand))
}

/// The printer at `address`, opened, when it is a `brand`.
#[cfg(windows)]
fn open_brand(address: &str, brand: Brand) -> Result<device::Connection, PrinterError> {
    let (connection, found) = open(address)?;
    if found != brand {
        return Err(PrinterError::Io(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            format!("{address} is a {found:?}, not a {brand:?}"),
        )));
    }
    Ok(connection)
}

fn not_here(address: &str) -> PrinterError {
    PrinterError::Io(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        format!("{address} is not plugged in"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usb_addresses() {
        assert!(is_usb("usb:000H6Z560817"));
        assert!(!is_usb("192.168.1.57"));
    }

    #[test]
    fn a_network_address_is_never_on_usb() {
        assert!(!is_present("192.168.1.57"));
    }

    #[test]
    fn the_network_serial_has_no_leading_zeros() {
        assert!(has_serial("usb:000H6Z560817", "H6Z560817"));
        assert!(has_serial("usb:000H6Z560817", "h6z560817 "));
        assert!(!has_serial("usb:000H6Z560817", "H6Z560818"));
        assert!(!has_serial("usb:000", ""));
    }
}
