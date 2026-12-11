use slint::Model;
use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};
use std::time::Duration;

slint::include_modules!();

mod history;
mod probes;
mod serial;
mod settings;
mod terminal;
mod usb;

fn refresh(ui: &MainWindow) {
    match usb::scan() {
        Ok((devices, usb_devices, report)) => {
            ui.set_scan_status(format!("Automatic | {} connected", devices.len()).into());

            if ui.get_usb_report().as_str() != report {
                ui.set_programmers(ModelRc::new(VecModel::from(devices)));
                ui.set_usb_devices(ModelRc::new(VecModel::from(usb_devices)));
                ui.set_usb_report(report.into());
            }
        }

        Err(error) => {
            ui.set_scan_status(format!("USB scan failed: {error}").into());
            ui.set_programmers(ModelRc::new(VecModel::<Programmer>::default()));
            ui.set_usb_devices(ModelRc::new(VecModel::<UsbDevice>::default()));
            ui.set_usb_report("".into());
        }
    }
}

fn main() -> Result<(), slint::PlatformError> {
    slint::BackendSelector::new().select()?;
    slint::set_xdg_app_id("net.mistyhome.Programmer")?;
    let ui = MainWindow::new()?;

    if let Err(e) = history::init(&ui) {
        ui.set_probe_report(format!("History error: {e}\n").into());
    }

    ui.on_contact_url(|| {
        let encoded: [u8; 21] = [
            0x3b, 0x34, 0x35, 0x2e, 0x32, 0x3f, 0x28, 0x37, 0x33, 0x29, 0x2e, 0x1a, 0x3d, 0x37,
            0x3b, 0x33, 0x36, 0x74, 0x39, 0x35, 0x37,
        ];
        let address: String = encoded.into_iter().map(|b| char::from(b ^ 0x5a)).collect();

        format!("mailto:{address}").into()
    });

    ui.set_app_version(
        env!("CARGO_PKG_VERSION")
            .replace("-pre-alpha", " Pre-Alpha")
            .into(),
    );

    let sound = match settings::init(&ui) {
        Ok(player) => Some(player),
        Err(error) => {
            ui.set_general_status(format!("Settings error: {error}").into());
            None
        }
    };

    refresh(&ui);

    let weak = ui.as_weak();
    let timer = Timer::default();

    timer.start(TimerMode::Repeated, Duration::from_secs(2), move || {
        if let Some(ui) = weak.upgrade() {
            let before = programmer_keys(&ui);
            let valid = ui.get_scan_status().as_str().starts_with("Automatic");

            refresh(&ui);

            if valid
                && ui.get_scan_status().as_str().starts_with("Automatic")
                && before != programmer_keys(&ui)
            {
                if let Some(player) = &sound {
                    player.action(&ui);
                }
            }
        }
    });

    let weak = ui.as_weak();

    ui.on_programmer_run(move |device, command| {
        let Some(ui) = weak.upgrade() else {
            return;
        };

        if ui.get_inspect_busy() {
            return;
        }

        if command.trim().is_empty() {
            return;
        }

        if let Err(e) = history::record(&ui, command.as_str()) {
            ui.set_probe_report(format!("{}\nHistory error: {e}\n", ui.get_probe_report()).into());
        }

        let command = command.trim().to_ascii_lowercase();

        if command == "help" {
            ui.set_probe_report(
                format!(
                    "{}\nCommands:\n  info\n  inspect\n  target info\n  help\n",
                    ui.get_probe_report()
                )
                .into(),
            );
            return;
        }

        let check_target = match command.as_str() {
            "info" => false,
            "inspect" | "target info" => true,
            _ => {
                ui.set_probe_report(
                    format!(
                        "{}\nUnknown command: {command}\nType help.\n",
                        ui.get_probe_report()
                    )
                    .into(),
                );
                return;
            }
        };

        let present = ui.get_programmers().iter().any(|p| {
            p.address == device.address && p.usb_id == device.usb_id && p.serial == device.serial
        });

        if !present {
            ui.set_probe_report(
                format!(
                    "{}\nSelect an available programmer with Use.\n",
                    ui.get_probe_report()
                )
                .into(),
            );
            return;
        }

        ui.set_inspect_busy(true);

        ui.set_probe_report(
            format!("{}\n> {command} - {}\n", ui.get_probe_report(), device.name).into(),
        );

        let weak = ui.as_weak();

        let generation = ui.get_programmer_generation();
        std::thread::spawn(move || {
            let report = probes::inspect(&device, check_target);

            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak.upgrade() {
                    if ui.get_programmer_generation() != generation {
                        ui.set_inspect_busy(false);
                        return;
                    }

                    ui.set_probe_report(format!("{}{}\n", ui.get_probe_report(), report).into());

                    ui.set_inspect_busy(false);
                }
            });
        });
    });

    let _serial_timer = serial::attach(&ui);

    ui.show()?;

    let _terminal = match terminal::attach(&ui) {
        Ok(session) => Some(session),
        Err(error) => {
            ui.set_terminal_error(format!("Terminal error: {error}").into());
            None
        }
    };

    slint::run_event_loop()
}

fn programmer_keys(ui: &MainWindow) -> Vec<String> {
    let mut keys: Vec<String> = ui
        .get_programmers()
        .iter()
        .map(|p| format!("{}:{}:{}", p.usb_id, p.address, p.serial))
        .collect();
    keys.sort();
    keys
}
