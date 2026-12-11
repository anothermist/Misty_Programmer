use std::fs;
use std::path::Path;

use crate::{Programmer, UsbDevice};

fn read(path: &Path, name: &str) -> String {
    fs::read_to_string(path.join(name))
        .unwrap_or_default()
        .trim()
        .to_owned()
}

fn classify(vid: &str, pid: &str, product: &str) -> Option<(&'static str, &'static str)> {
    let name = product.to_ascii_lowercase();

    match (vid, pid) {
        (
            "0483",
            "3744" | "3748" | "374a" | "374b" | "374d" | "374e" | "374f" | "3752" | "3753" | "3754",
        ) => Some(("ST-Link", "probe-rs")),

        ("16c0", "05dc") | ("03eb", "c7b4") => Some(("USBasp", "AVRDUDE")),

        ("1781", "0c9f") => Some(("USBtinyISP", "AVRDUDE")),

        ("03eb", "2104") => Some(("AVRISP mkII", "AVRDUDE")),
        ("03eb", "2103") => Some(("JTAGICE mkII", "AVRDUDE")),
        ("03eb", "2141") => Some(("Atmel-ICE", "AVRDUDE")),

        _ if name.contains("st-link") || name.contains("stlink") => Some(("ST-Link", "probe-rs")),

        _ if name.contains("j-link") || name.contains("jlink") => Some(("J-Link", "probe-rs")),

        _ if name.contains("cmsis-dap") => Some(("CMSIS-DAP", "probe-rs")),

        _ if name.contains("usbasp") => Some(("USBasp", "AVRDUDE")),

        _ => None,
    }
}

fn link_speed(speed: &str) -> String {
    match speed {
        "1.5" => "1.5 Mbit/s".into(),
        "12" => "12 Mbit/s".into(),
        "480" => "480 Mbit/s".into(),
        "5000" => "5 Gbit/s - Gen 1".into(),
        "10000" => "10 Gbit/s - Gen 2".into(),
        "20000" => "20 Gbit/s - Gen 2x2".into(),
        "" | "0" | "unknown" => "Unknown".into(),
        value => format!("{value} Mbit/s"),
    }
}

pub fn scan() -> std::io::Result<(Vec<Programmer>, Vec<UsbDevice>, String)> {
    let mut programmers = Vec::new();
    let mut rows = Vec::new();
    let mut report = Vec::new();

    for entry in fs::read_dir("/sys/bus/usb/devices")?.flatten() {
        let path = entry.path();

        let vid = read(&path, "idVendor");
        let pid = read(&path, "idProduct");

        if vid.is_empty() || pid.is_empty() {
            continue;
        }

        let manufacturer = read(&path, "manufacturer");
        let product = read(&path, "product");
        let serial = read(&path, "serial");

        let Ok(bus) = read(&path, "busnum").parse::<u32>() else {
            continue;
        };

        let Ok(device) = read(&path, "devnum").parse::<u32>() else {
            continue;
        };

        let version = read(&path, "version");
        let speed = read(&path, "speed");
        let usb_id = format!("{vid}:{pid}");
        let address = format!("{bus:03}:{device:03}");

        report.push(format!(
            "{address}|{usb_id}|{version}|{speed}|{manufacturer}|{product}|{serial}"
        ));

        let fast_link = speed.parse::<f64>().is_ok_and(|v| v >= 5000.0);

        rows.push((
            bus,
            device,
            UsbDevice {
                address: address.clone().into(),
                usb_id: usb_id.clone().into(),
                version: version.into(),
                speed: link_speed(&speed).into(),
                manufacturer: manufacturer.into(),
                product: product.clone().into(),
                fast_link,
            },
        ));

        if let Some((kind, backend)) = classify(&vid, &pid, &product) {
            programmers.push(Programmer {
                name: if product.is_empty() {
                    kind.into()
                } else {
                    product.into()
                },
                usb_id: usb_id.into(),
                address: address.into(),
                serial: serial.into(),
                backend: backend.into(),
            });
        }
    }

    rows.sort_by_key(|r| (r.0, r.1));
    report.sort();

    programmers.sort_by(|a, b| a.address.as_str().cmp(b.address.as_str()));

    Ok((
        programmers,
        rows.into_iter().map(|r| r.2).collect(),
        report.join("\\n"),
    ))
}
