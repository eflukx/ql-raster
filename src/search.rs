//! Finding printers: on USB (Brother and Zebra) and on the network (Brother QL), in one list.
//!
//! How to use: [`printers`] in a thread of its own (it takes `wait`, 1.5 s is plenty), with
//! the IPv4 addresses of printers already known (their networks are searched too).
//!
//! Working principle: USB from Windows' device list ([`usb::find_all`]); a Brother there is
//! asked its model over USB, unless a [`crate::monitor`] link found it on the network too (then
//! from there: a USB request holds the printer to USB for a few seconds). The network with
//! [`net::discover`]: one SNMP request to every address, Brother QLs kept.

use std::net::Ipv4Addr;
use std::time::Duration;

use crate::{Brand, monitor, net, usb};

/// A printer found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Its address, as [`crate::Printer::new`] and [`monitor::Link::start`] take it:
    /// `usb:<serial>` or an IP address.
    pub address: String,
    /// Its brand.
    pub brand: Brand,
    /// Its model (`Brother QL-810W`, `Zebra`).
    pub model: String,
    /// Its own name (`LabelPrinter_2`), when it has one (on the network).
    pub name: Option<String>,
}

impl Found {
    /// Whether it is on USB.
    #[must_use]
    pub fn is_usb(&self) -> bool {
        usb::is_usb(&self.address)
    }
}

/// The printers on USB, then those answering on this PC's network and the networks of
/// `known`, within `wait`.
#[must_use]
pub fn printers(wait: Duration, known: &[Ipv4Addr]) -> Vec<Found> {
    let mut found: Vec<Found> = usb::find_all()
        .into_iter()
        .map(|printer| {
            let model = match printer.brand {
                Brand::Zebra => monitor::zebra_model(&printer.address),
                // Not over USB when it answers on the network.
                Brand::Brother => monitor::network_status(&printer.address)
                    .map_or_else(|| usb::query_status(&printer.address), Ok)
                    .map_or_else(
                        |_| "Brother QL".to_owned(),
                        |status| format!("Brother {}", status.model),
                    ),
            };
            Found {
                address: printer.address,
                brand: printer.brand,
                model,
                name: None,
            }
        })
        .collect();
    found.extend(
        net::discover(wait, known)
            .into_iter()
            .filter(net::Found::is_brother_ql)
            .map(|device| Found {
                address: device.address.to_string(),
                brand: Brand::Brother,
                model: device.model,
                name: device.name,
            }),
    );
    found
}
