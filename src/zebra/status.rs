//! A Zebra's host status: its answer to `~HS`.
//!
//! How to use: send `~HS`, read until three ETX have come, [`HostStatus::parse`] the bytes.
//! [`HostStatus::problems`] lists what stops it printing; [`HostStatus::is_idle`] tells when
//! it has printed everything it was sent.
//!
//! Working principle (ZPL II reference, `~HS`): three strings, each between STX and ETX and
//! followed by CR LF, fields separated by commas:
//! 1. `aaa,b,c,dddd,eee,f,g,h,iii,j,k,l`: communication settings, paper out, paused, label
//!    length in dots, formats in the receive buffer, buffer full, diagnostic mode, partial
//!    format, unused, corrupt RAM, under temperature, over temperature.
//! 2. `mmm,n,o,p,q,r,s,t,uuuuuuuu,v,www`: function settings, unused, head up, ribbon out,
//!    thermal transfer, print mode, print width mode, label waiting, labels remaining in the
//!    batch, format while printing, graphics stored.
//! 3. `xxxx,y`: password, static RAM installed (not read).

/// The host status of a Zebra.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)]
pub struct HostStatus {
    /// Out of labels.
    pub paper_out: bool,
    /// Paused (the feed button, or after an error).
    pub paused: bool,
    /// The label length it is set to, in dots.
    pub label_length: u32,
    /// Label formats received and not yet printed.
    pub formats_in_buffer: u32,
    /// The receive buffer is full.
    pub buffer_full: bool,
    /// A format is coming in (its start received, its end not yet).
    pub partial_format: bool,
    /// Its RAM was found corrupt (settings lost).
    pub corrupt_ram: bool,
    /// The head is too cold.
    pub under_temperature: bool,
    /// The head is too hot.
    pub over_temperature: bool,
    /// The head (the lid) is open.
    pub head_up: bool,
    /// Out of ribbon (only means something in thermal transfer).
    pub ribbon_out: bool,
    /// Set to print with a ribbon; else direct thermal.
    pub thermal_transfer: bool,
    /// Labels of the current batch still to print.
    pub labels_remaining: u32,
}

impl HostStatus {
    /// The status from the printer's answer; `None` when it isn't one (fewer than two
    /// strings, or fields missing).
    #[must_use]
    pub fn parse(answer: &[u8]) -> Option<Self> {
        let text = String::from_utf8_lossy(answer);
        let mut strings = text
            .split('\u{2}')
            .skip(1)
            .filter_map(|part| part.split('\u{3}').next())
            .map(|string| string.split(',').map(str::trim).collect::<Vec<_>>());
        let first = strings.next()?;
        let second = strings.next()?;
        if first.len() < 12 || second.len() < 9 {
            return None;
        }
        let flag = |field: &str| field == "1";
        let number = |field: &str| field.parse::<u32>().ok();

        Some(Self {
            paper_out: flag(first[1]),
            paused: flag(first[2]),
            label_length: number(first[3])?,
            formats_in_buffer: number(first[4])?,
            buffer_full: flag(first[5]),
            partial_format: flag(first[7]),
            corrupt_ram: flag(first[9]),
            under_temperature: flag(first[10]),
            over_temperature: flag(first[11]),
            head_up: flag(second[2]),
            ribbon_out: flag(second[3]),
            thermal_transfer: flag(second[4]),
            labels_remaining: number(second[8])?,
        })
    }

    /// What keeps it from printing, in words; empty when nothing does.
    #[must_use]
    pub fn problems(&self) -> Vec<&'static str> {
        [
            (self.paper_out, "out of labels"),
            (self.head_up, "head open"),
            (self.thermal_transfer && self.ribbon_out, "out of ribbon"),
            (self.paused, "paused"),
            (self.under_temperature, "head too cold"),
            (self.over_temperature, "head too hot"),
            (self.corrupt_ram, "memory corrupt"),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect()
    }

    /// Whether it has nothing left to print: no format coming in or waiting, no label of a
    /// batch.
    #[must_use]
    pub fn is_idle(&self) -> bool {
        !self.partial_format && self.formats_in_buffer == 0 && self.labels_remaining == 0
    }
}

/// The model from a `~HI` answer (`\x02GK420t-200dpi,V61.17.17Z,8,8176KB\x03`): its first
/// field without the head's nominal resolution (`-200dpi`: 8 dots per mm, 203 dpi), as
/// `Zebra GK420t`. `None` when it isn't one.
#[must_use]
pub fn model_from_identification(answer: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(answer);
    let inner = text.split('\u{2}').nth(1)?.split('\u{3}').next()?;
    let field = inner.split(',').next()?.trim();
    let model = match field.rsplit_once('-') {
        Some((model, resolution))
            if resolution.to_ascii_lowercase().ends_with("dpi")
                && resolution[..resolution.len() - 3]
                    .chars()
                    .all(|c| c.is_ascii_digit()) =>
        {
            model
        }
        _ => field,
    };
    if model.is_empty() {
        return None;
    }
    Some(if model.starts_with("Zebra") {
        model.to_owned()
    } else {
        format!("Zebra {model}")
    })
}

/// Whether `answer` holds all three strings of a `~HS` answer.
#[must_use]
pub fn is_complete(answer: &[u8]) -> bool {
    answer.iter().filter(|&&byte| byte == 0x03).count() >= 3
}

#[cfg(test)]
mod tests {
    use super::*;

    const READY: &[u8] = b"\x02030,0,0,0152,000,0,0,0,000,0,0,0\x03\r\n\
        \x02001,0,0,0,1,2,6,0,00000000,1,000\x03\r\n\
        \x021234,0\x03\r\n";

    #[test]
    fn a_ready_printer() {
        let status = HostStatus::parse(READY).unwrap();
        assert_eq!(status.label_length, 152);
        assert!(status.thermal_transfer);
        assert!(status.is_idle());
        assert!(status.problems().is_empty());
        let coming_in = String::from_utf8_lossy(READY).replacen(",0,0,0,000,", ",0,0,1,000,", 1);
        assert!(!HostStatus::parse(coming_in.as_bytes()).unwrap().is_idle());
        assert!(is_complete(READY));
        assert!(!is_complete(&READY[..60]));
    }

    #[test]
    fn printing_and_out_of_labels() {
        let answer = b"\x02030,1,1,0152,002,0,0,0,000,0,0,0\x03\r\n\
            \x02001,0,1,1,0,2,6,0,00000003,1,000\x03\r\n\x021234,0\x03\r\n";
        let status = HostStatus::parse(answer).unwrap();
        assert_eq!((status.formats_in_buffer, status.labels_remaining), (2, 3));
        assert!(!status.is_idle());
        // Direct thermal: no ribbon to run out of.
        assert_eq!(status.problems(), ["out of labels", "head open", "paused"]);
    }

    #[test]
    fn the_model_from_the_identification() {
        assert_eq!(
            model_from_identification(b"\x02GK420t,V61.17.17Z,8,8176KB\x03\r\n").as_deref(),
            Some("Zebra GK420t")
        );
        assert_eq!(
            model_from_identification(b"\x02GK420t-200dpi,V61.17.17Z,8,8176KB\x03").as_deref(),
            Some("Zebra GK420t")
        );
        assert_eq!(
            model_from_identification(b"\x02ZD420-300dpi,V84\x03").as_deref(),
            Some("Zebra ZD420")
        );
        assert_eq!(model_from_identification(b"\x02,V61\x03"), None);
        assert_eq!(model_from_identification(b"GK420t"), None);
    }

    #[test]
    fn not_a_status() {
        assert_eq!(HostStatus::parse(b""), None);
        assert_eq!(HostStatus::parse(b"\x02030,0,0\x03\r\n"), None);
        assert_eq!(HostStatus::parse(&READY[..40]), None);
    }
}
