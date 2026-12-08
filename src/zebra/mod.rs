//! Zebra label printers (ZPL II: GK420t and the like): a label bitmap as a ZPL job.
//!
//! How to use: draw the label at the printer's resolution ([`crate::label::Dpi::ZEBRA_203`]),
//! one bitmap row per dot along the feed, as wide as the label across the head:
//! `zebra::job_bytes(&bitmap, &Settings::default())`, and send the bytes as they are with
//! [`crate::Printer`]: over the network to TCP 9100, or on USB (`usb:<serial>`, from
//! [`crate::usb::find_all`]), where it returns once the label is printed. [`HostStatus`]: what
//! the printer says about itself. Label sizes: [`crate::media::ZEBRA_MEDIA`], which the user
//! picks (the printer doesn't know it).
//!
//! Working principle: one label format (`^XA` … `^XZ`) per page: print width (`^PW`) and label
//! length (`^LL`) from the bitmap, the bitmap as one graphic field (`^GFA`) at the top left.
//! The field is hexadecimal with ZPL's ASCII compression: runs of a digit as a count letter
//! (`G`–`Y` 1–19, `g`–`z` 20–400) and the digit, `,` the rest of the row white, `!` the rest
//! black, `:` the row above again. A dot that is black in the bitmap is a 1 bit, burnt. The
//! first row leaves the printer first. [`Settings`] left at `None` keep what the printer is
//! set to (its configuration, or Zebra Setup Utilities).

use std::fmt::Write as _;

use crate::label::Bitmap;

pub mod status;

pub use status::HostStatus;

/// Host status request: the answer is three strings ([`HostStatus`]).
pub const HOST_STATUS: &[u8] = b"~HS";

/// Host identification: `GK420t,V61.17.17Z,8,8176KB` (model, firmware, dots per mm, memory)
/// between STX and ETX ([`status::model_from_identification`]).
pub const HOST_IDENTIFICATION: &[u8] = b"~HI";

/// Cancels every format the printer holds, the one printing too.
pub const CANCEL_ALL: &[u8] = b"~JA";

/// How the printer burns the label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// With a ribbon on plain labels (`^MTT`).
    ThermalTransfer,
    /// On direct-thermal labels, no ribbon (`^MTD`).
    DirectThermal,
}

/// How the printer finds the start of a label (`^MN`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tracking {
    /// Die-cut labels with a gap between them (`^MNY`, "web").
    Gap,
    /// A black mark on the back (`^MNM`).
    Mark,
    /// Continuous media: the label is as long as `^LL` says (`^MNN`).
    Continuous,
}

/// Print settings sent with a job; `None` keeps the printer's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Settings {
    /// Ribbon or direct thermal.
    pub method: Option<Method>,
    /// Gap, mark or continuous.
    pub tracking: Option<Tracking>,
    /// Darkness 0–30 (`~SD`, stays set on the printer).
    pub darkness: Option<u8>,
    /// Print speed in inches per second (`^PR`; the GK420t does 2–5).
    pub speed: Option<u8>,
    /// Copies of each page (`^PQ`); 0 and 1 are one.
    pub copies: u32,
}

/// A ZPL job printing `bitmap` as one label.
#[must_use]
pub fn job_bytes(bitmap: &Bitmap, settings: &Settings) -> Vec<u8> {
    pages_bytes(std::slice::from_ref(bitmap), settings)
}

/// A ZPL job printing each bitmap as a label, in order.
#[must_use]
pub fn pages_bytes(pages: &[Bitmap], settings: &Settings) -> Vec<u8> {
    let mut zpl = String::new();

    // A tilde command acts at once, outside a format.
    if let Some(darkness) = settings.darkness {
        let _ = write!(zpl, "~SD{:02}", darkness.min(30));
    }

    for page in pages {
        zpl.push_str("^XA");
        match settings.method {
            Some(Method::ThermalTransfer) => zpl.push_str("^MTT"),
            Some(Method::DirectThermal) => zpl.push_str("^MTD"),
            None => {}
        }
        match settings.tracking {
            Some(Tracking::Gap) => zpl.push_str("^MNY"),
            Some(Tracking::Mark) => zpl.push_str("^MNM"),
            Some(Tracking::Continuous) => zpl.push_str("^MNN"),
            None => {}
        }
        if let Some(speed) = settings.speed {
            let _ = write!(zpl, "^PR{speed}");
        }
        let _ = write!(zpl, "^PW{}^LL{}^LH0,0^FO0,0", page.width(), page.height());
        graphic_field(page, &mut zpl);
        zpl.push_str("^FS");
        if settings.copies > 1 {
            let _ = write!(zpl, "^PQ{}", settings.copies);
        }
        zpl.push_str("^XZ\n");
    }
    zpl.into_bytes()
}

/// Appends `^GFA` with the bitmap, compressed.
fn graphic_field(bitmap: &Bitmap, zpl: &mut String) {
    let row_bytes = bitmap.width().div_ceil(8);
    let total = row_bytes * bitmap.height();
    let _ = write!(zpl, "^GFA,{total},{total},{row_bytes},");

    let mut previous: Option<String> = None;
    for y in 0..bitmap.height() {
        let row = hex_row(bitmap, y, row_bytes);
        if previous.as_ref() == Some(&row) {
            zpl.push(':');
        } else {
            compress_row(&row, zpl);
            previous = Some(row);
        }
    }
}

/// Row `y` as upper-case hexadecimal, `row_bytes` bytes, the first dot the high bit.
fn hex_row(bitmap: &Bitmap, y: u32, row_bytes: u32) -> String {
    let mut row = String::with_capacity(2 * row_bytes as usize);
    for byte in 0..row_bytes {
        let mut value = 0_u8;
        for bit in 0..8 {
            if bitmap.get(byte * 8 + bit, y) {
                value |= 0x80 >> bit;
            }
        }
        let _ = write!(row, "{value:02X}");
    }
    row
}

/// One hexadecimal row with ZPL's ASCII compression.
fn compress_row(row: &str, out: &mut String) {
    let digits = row.as_bytes();
    // The rest of the row white (`,`) or black (`!`) needs no digits.
    let tail = |digit: u8| digits.iter().rev().take_while(|&&d| d == digit).count();
    let (body, end) = match (tail(b'0'), tail(b'F')) {
        (zeros, _) if zeros > 0 => (&digits[..digits.len() - zeros], Some(',')),
        (_, ones) if ones > 1 => (&digits[..digits.len() - ones], Some('!')),
        _ => (digits, None),
    };

    let mut i = 0;
    while i < body.len() {
        let digit = body[i];
        let run = body[i..].iter().take_while(|&&d| d == digit).count();
        push_run(digit, run, out);
        i += run;
    }
    if let Some(end) = end {
        out.push(end);
    }
}

/// `run` times `digit`: a count (`g`–`z` 20–400 plus `G`–`Y` 1–19) and the digit.
fn push_run(digit: u8, mut run: usize, out: &mut String) {
    while run > 0 {
        let count = run.min(419);
        if count <= 2 {
            // A count saves nothing.
            for _ in 0..count {
                out.push(char::from(digit));
            }
        } else {
            // Both below 21: count / 20 ≤ 20, count % 20 ≤ 19.
            #[allow(clippy::cast_possible_truncation)]
            let (tens, ones) = ((count / 20) as u8, (count % 20) as u8);
            if tens > 0 {
                out.push(char::from(b'f' + tens));
            }
            if ones > 0 {
                out.push(char::from(b'F' + ones));
            }
            out.push(char::from(digit));
        }
        run -= count;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::label::{Length, Run, TextLabel};

    /// The bitmap back from a `^GFA` field: an independent reading of the compression.
    fn decode(zpl: &str) -> Bitmap {
        let field = zpl.split("^GFA,").nth(1).unwrap();
        let mut parts = field.splitn(4, ',');
        let total: u32 = parts.next().unwrap().parse().unwrap();
        let _: u32 = parts.next().unwrap().parse().unwrap();
        let row_bytes: u32 = parts.next().unwrap().parse().unwrap();
        let data = parts.next().unwrap().split("^FS").next().unwrap();
        let width = row_bytes as usize * 2;

        let mut rows: Vec<String> = Vec::new();
        let mut row = String::new();
        let mut count = 0;
        for c in data.chars() {
            match c {
                'G'..='Y' => count += c as usize - 'F' as usize,
                'g'..='z' => count += 20 * (c as usize - 'f' as usize),
                ',' | '!' => {
                    let fill = if c == ',' { '0' } else { 'F' };
                    while row.len() < width {
                        row.push(fill);
                    }
                }
                ':' => row.clone_from(rows.last().unwrap()),
                _ => {
                    for _ in 0..count.max(1) {
                        row.push(c);
                    }
                    count = 0;
                }
            }
            assert!(row.len() <= width, "row overflows: {row}");
            if row.len() == width {
                rows.push(std::mem::take(&mut row));
            }
        }
        assert!(row.is_empty());
        assert_eq!(total, row_bytes * rows.len() as u32);

        let height = u32::try_from(rows.len()).unwrap();
        let mut bitmap = Bitmap::new(row_bytes * 8, height);
        for (y, row) in rows.iter().enumerate() {
            for (byte, pair) in row.as_bytes().chunks(2).enumerate() {
                let value = u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap();
                for bit in 0..8 {
                    if value & (0x80 >> bit) != 0 {
                        bitmap.set((byte * 8 + bit) as i64, y as i64, true);
                    }
                }
            }
        }
        bitmap
    }

    fn same_dots(a: &Bitmap, b: &Bitmap) {
        for y in 0..a.height().max(b.height()) {
            for x in 0..a.width().max(b.width()) {
                assert_eq!(a.get(x, y), b.get(x, y), "dot {x},{y}");
            }
        }
    }

    #[test]
    fn a_text_label_comes_back_dot_for_dot() {
        let media = crate::Media::by_id("z38x19").unwrap();
        let (across, length) = (
            u32::from(media.print_pins),
            u32::from(media.print_length_dots),
        );
        let bitmap = TextLabel::new("Rack 4\n**do not move**").render(
            across,
            Length::Fixed(length),
            Run::AcrossTape,
        );
        let zpl = String::from_utf8(job_bytes(&bitmap, &Settings::default())).unwrap();

        assert!(zpl.starts_with("^XA^PW304^LL152^LH0,0^FO0,0^GFA,5776,5776,38,"));
        assert!(zpl.ends_with("^FS^XZ\n"));
        same_dots(&decode(&zpl), &bitmap);
        // Compressed well below the plain hexadecimal.
        assert!(zpl.len() < 5776, "{} bytes", zpl.len());
    }

    #[test]
    fn odd_widths_runs_and_row_ends() {
        // 21 dots: 3 bytes a row, the last 3 bits padding.
        let mut bitmap = Bitmap::new(21, 6);
        bitmap.fill_rect(0, 1, 21, 1); // black to the edge, padding white
        bitmap.fill_rect(0, 2, 16, 1); // black, then white: ","
        bitmap.fill_rect(0, 3, 16, 1); // the same again: ":"
        bitmap.set(20, 4, true);
        bitmap.fill_rect(8, 5, 8, 1);
        let zpl = String::from_utf8(job_bytes(&bitmap, &Settings::default())).unwrap();
        assert!(zpl.contains("^GFA,18,18,3,,KF8JF,:K0800FF,^FS"), "{zpl}");
        same_dots(&decode(&zpl), &bitmap);
    }

    #[test]
    fn long_runs_take_several_counts() {
        let mut out = String::new();
        push_run(b'A', 1, &mut out);
        push_run(b'A', 20, &mut out);
        push_run(b'A', 39, &mut out);
        push_run(b'A', 400, &mut out);
        push_run(b'A', 1000, &mut out);
        // 1000 = 419 + 419 + 162 (h × 8 = 160, H = 2).
        assert_eq!(out, "AgAgYAzAzYAzYAnHA");
    }

    #[test]
    fn a_black_row_end_is_a_bang() {
        let mut bitmap = Bitmap::new(32, 1);
        bitmap.fill_rect(8, 0, 24, 1);
        let zpl = String::from_utf8(job_bytes(&bitmap, &Settings::default())).unwrap();
        assert!(zpl.contains("^GFA,4,4,4,00!^FS"), "{zpl}");
        same_dots(&decode(&zpl), &bitmap);
    }

    #[test]
    fn settings_and_pages() {
        let settings = Settings {
            method: Some(Method::ThermalTransfer),
            tracking: Some(Tracking::Gap),
            darkness: Some(25),
            speed: Some(3),
            copies: 2,
        };
        let page = Bitmap::new(8, 1);
        let zpl = String::from_utf8(pages_bytes(&[page.clone(), page], &settings)).unwrap();
        assert_eq!(
            zpl,
            "~SD25\
             ^XA^MTT^MNY^PR3^PW8^LL1^LH0,0^FO0,0^GFA,1,1,1,,^FS^PQ2^XZ\n\
             ^XA^MTT^MNY^PR3^PW8^LL1^LH0,0^FO0,0^GFA,1,1,1,,^FS^PQ2^XZ\n"
        );
    }
}
