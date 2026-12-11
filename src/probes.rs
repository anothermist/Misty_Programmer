use crate::Programmer;
use probe_rs::{
    Permissions,
    config::TargetSelector,
    probe::{WireProtocol, list::Lister},
};
use std::fmt::Write;

pub fn inspect(device: &Programmer, check_target: bool) -> String {
    let mut report = format!(
        "Programmer: {}\nBackend: {}\nUSB ID: {}\nUSB address: {}\nSerial: {}\n",
        device.name, device.backend, device.usb_id, device.address, device.serial
    );

    if device.backend != "probe-rs" {
        report.push_str("\nUSB device detected\nAVR target inspection requires chip selection.\n");
        return report;
    }

    if device.serial.is_empty() {
        report.push_str("Error: Programmer serial number unavailable\n");
        return report;
    }

    let lister = Lister::new();

    let mut matches = lister.list_all().into_iter().filter(|p| {
        format!("{:04x}:{:04x}", p.vendor_id, p.product_id) == device.usb_id.as_str()
            && p.serial_number.as_deref() == Some(device.serial.as_str())
    });

    let Some(info) = matches.next() else {
        report.push_str("Error: Programmer not found\n");
        return report;
    };

    if matches.next().is_some() {
        report.push_str("Error: Ambiguous programmer identity\n");
        return report;
    }

    let mut probe = match info.open() {
        Ok(probe) => probe,
        Err(error) => {
            let _ = writeln!(report, "Access error: {error}");
            return report;
        }
    };

    let voltage = match probe.get_target_voltage() {
        Ok(Some(v)) => format!("{v:.3} V"),
        Ok(None) => "Not supported".into(),
        Err(e) => format!("Unavailable: {e}"),
    };

    let _ = writeln!(
        report,
        "Probe: {}\nAccess: OK\nTarget voltage: {}\n\
         ARM: {}\nRISC-V: {}\nXtensa: {}",
        probe.get_name(),
        voltage,
        probe.has_arm_debug_interface(),
        probe.has_riscv_interface(),
        probe.has_xtensa_interface()
    );

    if !check_target {
        return report;
    }

    report.push_str("\nTarget information\n");

    if !probe.has_arm_debug_interface() {
        report.push_str("ARM SWD inspection unavailable\n");
        return report;
    }

    let result = (|| -> Result<String, Box<dyn std::error::Error>> {
        probe.select_protocol(WireProtocol::Swd)?;
        let speed = probe.set_speed(1000)?;
        let session = probe.attach(TargetSelector::Auto, Permissions::default())?;

        Ok(format!(
            "Target: {}\nArchitecture: {:?}\nCores: {:?}\nSWD speed: {} kHz",
            session.target().name,
            session.architecture(),
            session.list_cores(),
            speed
        ))
    })();

    match result {
        Ok(info) => report.push_str(&info),
        Err(error) => {
            let _ = writeln!(report, "Target identification failed: {error}");
        }
    }

    report
}
