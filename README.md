# ql-raster

Brother QL label printers from Rust, without Brother's driver or b-PAC: draw a label as a
1-bit bitmap, turn it into a raster job, print it over the network (TCP 9100) or USB, and read
the printer's status.

Tested on the QL-710W and QL-810W; the QL-720NW, QL-800 and QL-820NWB follow the same
reference.

## What's in it

| Module | What it does |
|---|---|
| `label` | Labels as 1-bit bitmaps at the printer's resolution (`Dpi`: 300 on a QL, 203 on most Zebras): `Bitmap`, `TextLabel` (lines set as large as they fit within a margin, `*bold*` and `_italic_`), typefaces Barlow, Roboto and Source Serif 4 (compiled in, OFL). |
| `media` | Every tape and label size of the 720-pin QL printers, with its print area on the head; the standard labels of a 4-inch Zebra (`z38x19`, …: a Zebra doesn't report which it has). |
| `raster` | A bitmap as raster lines for the head; PackBits (TIFF) compression. |
| `job` | The command stream of a job: pages, cutting (each, at the end, off), high resolution, compression. |
| `status` | The 32-byte status block: model, errors, loaded media. |
| `net` | Jobs over TCP 9100; status, model, name and serial over SNMP; searching the network for printers. Feature `net` (default). |
| `Printer` | A printer by its address, network or USB alike, Brother or Zebra: `PrinterStatus` (ready, problems, model, media loaded), the job for labels on a medium (`job_bytes` with `JobOptions`), send it, abort. |
| `monitor` | For apps: per printer a thread that keeps its status and prints jobs (checked right before against the medium loaded), the outcome back with a tag of the app's own; `Problem` for the app's own words. |
| `search` | The printers on USB (both brands) and on the network, in one list. |
| `usb` | The same on USB, addressed as `usb:<serial>`; Brothers and Zebras. Windows, through its own "USB Printing Support" driver: no Brother driver, no Zadig. |
| `zebra` | The same label bitmaps as a ZPL job for Zebra printers (GK420t): one compressed `^GFA` graphic per label; the host status (`~HS`). Over TCP 9100 or USB (`usb:<serial>`: `Printer` sends ZPL to a Zebra and waits until it has printed). |

## Example

```rust
use ql_raster::label::{Length, Run, TextLabel};
use ql_raster::{JobOptions, Printer};

let printer = Printer::new("192.168.1.57"); // or "usb:000H6Z560817"
let status = printer.status()?;
let media = status.loaded_media().ok_or("no known tape loaded")?;
let bitmap = TextLabel::new("Hello\n*label*").render(u32::from(media.print_pins), Length::Free, Run::AlongTape);
printer.send_job(&status.job_bytes(&[bitmap], media, &JobOptions::default())?)?;
```

In an app, `monitor::Link::start(address, wake)` keeps an eye on a printer and prints
`monitor::Job`s without the GUI waiting; `search::printers` finds them.

`cargo run --example print_text -- <printer> "first line" "second line"` prints on whatever tape
is loaded; `<printer>` is a host name, an IP address or `usb:<serial>`.

`cargo run --example zebra_text -- usb 38x19 "first line"` prints a label of 38 × 19 mm on the
first Zebra on USB (203 dpi); instead of `usb`: `usb:<serial>`, a host, or a `.zpl` file.

## Good to know

- A QL on USB *and* the network: every USB request (a status poll too) holds the printer to USB
  until USB has been quiet for about 6 seconds. Network jobs are accepted meanwhile but wait.
  Don't poll USB while printing over the network.
- The QL's own network port 9100 is one-way: status comes over SNMP, not as an answer on the
  socket.
- Over USB the QL prints while it receives and stops at a zero raster line without TIFF
  compression: blank lines go as `g` lines.

The Brother references the code is checked against are in `doc/`.

## Credits

The command definitions started from Ryan Kurte's
[rust-ptouch](https://github.com/ryankurte/rust-ptouch) (MPL-2.0), for the P-touch tape
printers. Thanks, Ryan!

## License

MIT or Apache-2.0, at your option. The fonts in `fonts/` are under the SIL Open Font License
(their licences are next to them).
