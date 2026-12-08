//! Prints a text label on a Zebra (ZPL, 203 dpi: GK420t), on standard labels of a size in mm.
//!
//! How to use: `cargo run --example zebra_text -- <target> <size> "line" …`, the size as
//! `57x19` (mm, one of [`ql_raster::media::ZEBRA_MEDIA`]).
//! `<target>`: `usb` (the first Zebra on USB, Windows), `usb:<serial>`, a host name or IP
//! address (TCP 9100), or a file ending in `.zpl` (the job, to look at). The width is across
//! the head. The printer's own darkness, speed and media settings are kept. `QL_USB_TRACE=1`
//! shows the USB traffic.

use ql_raster::label::{Length, Run, TextLabel};
use ql_raster::zebra::{self, Settings};
use ql_raster::{Brand, Media, Printer, usb};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let usage = "usage: zebra_text <usb, usb:serial, host or file.zpl> <size: 57x19> <line>…";
    let mut args = std::env::args().skip(1);
    let mut target = args.next().ok_or(usage)?;
    let size = args.next().ok_or(usage)?;
    let media = Media::by_id(&format!("z{size}")).ok_or_else(|| {
        let sizes: Vec<_> = Media::of(Brand::Zebra).iter().map(|m| &m.id[1..]).collect();
        format!("{size}: not a standard size ({})", sizes.join(", "))
    })?;
    let text = args.collect::<Vec<_>>().join("\n");

    let across = u32::from(media.print_pins);
    let length = u32::from(media.print_length_dots);
    // Lines across the wider side.
    let run = if length > across {
        Run::AlongTape
    } else {
        Run::AcrossTape
    };
    let (length, run) = (Length::Fixed(length), run);
    let bitmap = TextLabel::new(&text).render(across, length, run);
    let job = zebra::job_bytes(&bitmap, &Settings::default());
    println!(
        "{} × {} dots, {} bytes of ZPL",
        bitmap.width(),
        bitmap.height(),
        job.len()
    );

    if target.ends_with(".zpl") {
        std::fs::write(&target, &job)?;
        return Ok(());
    }
    if target == "usb" {
        let zebras: Vec<_> = usb::find_all()
            .into_iter()
            .filter(|found| found.brand == Brand::Zebra)
            .collect();
        println!("Zebras on USB: {zebras:?}");
        target = zebras.first().ok_or("no Zebra on USB")?.address.clone();
    }
    if usb::is_usb(&target) {
        let status = usb::zebra_status(&target)?;
        println!("{target}: {status:?}");
        let matching = Media::zebra_measured(status.label_length);
        if !matching.contains(&media) {
            let list: Vec<String> = matching.iter().map(ToString::to_string).collect();
            println!("note: the printer measured labels of {}", list.join(" or "));
        }
    }
    Printer::new(&target).send_job(&job)?;
    println!("printed");
    Ok(())
}
