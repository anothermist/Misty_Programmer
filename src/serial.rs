use crate::{MainWindow, SerialTab};
use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};
use std::{
    cell::RefCell,
    fs,
    os::unix::fs::FileTypeExt,
    path::{Path, PathBuf},
    rc::Rc,
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::Duration,
};

const SLOT_COUNT: usize = 8;
const LEGACY_BAUD_RATES: [u32; 8] = [9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600];
const BAUD_RATES: [u32; 30] = [
    50, 75, 110, 134, 150, 200, 300, 600, 1200, 1800, 2400, 4800, 9600, 19200, 38400, 57600,
    115200, 230400, 460800, 500000, 576000, 921600, 1000000, 1152000, 1500000, 2000000, 2500000,
    3000000, 3500000, 4000000,
];

enum Command {
    Send(String),
    Disconnect,
}

enum Event {
    Connected,
    Data(String),
    Closed(String),
}

struct Session {
    tx: Sender<Command>,
    rx: Receiver<Event>,
}

fn worker(path: String, baud: u32) -> Session {
    let (tx, commands) = mpsc::channel();
    let (events, rx) = mpsc::channel();

    thread::spawn(move || {
        let mut port = match serialport::new(&path, baud)
            .timeout(Duration::from_millis(50))
            .open()
        {
            Ok(port) => port,
            Err(error) => {
                let _ = events.send(Event::Closed(error.to_string()));
                return;
            }
        };

        if events.send(Event::Connected).is_err() {
            return;
        }

        let mut buffer = [0u8; 4096];

        let error = 'connection: loop {
            loop {
                match commands.try_recv() {
                    Ok(Command::Send(text)) => {
                        if let Err(e) = port.write_all(text.as_bytes()) {
                            break 'connection e.to_string();
                        }
                    }
                    Ok(Command::Disconnect) | Err(mpsc::TryRecvError::Disconnected) => {
                        break 'connection String::new();
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                }
            }

            match port.read(&mut buffer) {
                Ok(n) if n > 0 => {
                    let text = String::from_utf8_lossy(&buffer[..n]).into_owned();

                    if events.send(Event::Data(text)).is_err() {
                        return;
                    }
                }
                Ok(_) => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted
                    ) => {}
                Err(e) => break e.to_string(),
            }
        };

        let _ = events.send(Event::Closed(error));
    });

    Session { tx, rx }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct SlotConfig {
    path: String,
    #[serde(skip_serializing)]
    baud_index: i32,
    baud_rate: u32,
    reconnect: bool,
}

impl SlotConfig {
    fn effective_baud(&self) -> u32 {
        if BAUD_RATES.contains(&self.baud_rate) {
            self.baud_rate
        } else {
            LEGACY_BAUD_RATES[self.baud_index.clamp(0, 7) as usize]
        }
    }
}

impl Default for SlotConfig {
    fn default() -> Self {
        Self {
            path: String::new(),
            baud_index: 4,
            baud_rate: 0,
            reconnect: false,
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Config {
    active: usize,
    slots: Vec<SlotConfig>,
}

#[derive(Default)]
struct Slot {
    config: SlotConfig,
    session: Option<Session>,
    log: String,
    status: String,
    blocked: bool,
    stopping: bool,
}

impl Slot {
    fn append(&mut self, text: &str) {
        self.log.push_str(text);

        if self.log.len() > 131072 {
            let mut start = self.log.len() - 131072;
            while !self.log.is_char_boundary(start) {
                start += 1;
            }
            self.log.drain(..start);
        }
    }
}

struct State {
    slots: Vec<Slot>,
    active: usize,
    choices: Vec<String>,
    labels: Vec<String>,
}

fn config_path() -> PathBuf {
    dirs::config_dir()
        .unwrap()
        .join("Misty/Programmer/serial.json")
}

fn target(path: &str) -> Option<PathBuf> {
    let real = fs::canonicalize(path).ok()?;

    if !real.starts_with("/dev") || !fs::metadata(&real).ok()?.file_type().is_char_device() {
        return None;
    }

    let name = real.file_name()?;

    Path::new("/sys/class/tty")
        .join(name)
        .exists()
        .then_some(real)
}

fn aliases(directory: &str) -> Vec<String> {
    let mut result = fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path().to_string_lossy().into_owned())
        .filter(|path| target(path).is_some())
        .collect::<Vec<_>>();

    result.sort();
    result
}

fn preferred_path(path: &str) -> String {
    if path.starts_with("/dev/serial/") {
        return path.into();
    }

    if let Some(real) = target(path) {
        for directory in ["/dev/serial/by-id", "/dev/serial/by-path"] {
            for alias in aliases(directory) {
                if target(&alias).as_ref() == Some(&real) {
                    return alias;
                }
            }
        }
    }

    path.into()
}

fn available() -> Vec<String> {
    let mut result = vec!["Disabled".into()];

    let mut ports = serialport::available_ports()
        .unwrap_or_default()
        .into_iter()
        .filter(|p| {
            matches!(p.port_type, serialport::SerialPortType::UsbPort(_))
                || p.port_name.starts_with("/dev/ttyACM")
                || p.port_name.starts_with("/dev/ttyUSB")
        })
        .map(|p| preferred_path(&p.port_name))
        .collect::<Vec<_>>();

    ports.sort();
    ports.dedup();
    result.extend(ports);
    result
}

impl State {
    fn load() -> Self {
        let config: Config = match fs::read(config_path()) {
            Ok(data) => serde_json::from_slice(&data).unwrap_or_else(|e| {
                eprintln!("Serial settings error: {e}");
                Config::default()
            }),
            Err(_) => Config::default(),
        };

        let mut slots: Vec<Slot> = config
            .slots
            .into_iter()
            .take(SLOT_COUNT)
            .map(|mut config| {
                config.baud_rate = config.effective_baud();

                if config.path.is_empty() {
                    config.reconnect = false;
                }

                Slot {
                    config,
                    ..Slot::default()
                }
            })
            .collect();

        slots.resize_with(SLOT_COUNT, Slot::default);

        Self {
            slots,
            active: config.active.min(SLOT_COUNT - 1),
            choices: Vec::new(),
            labels: Vec::new(),
        }
    }

    fn save(&mut self) {
        let config = Config {
            active: self.active,
            slots: self.slots.iter().map(|s| s.config.clone()).collect(),
        };

        let result = (|| -> Result<(), Box<dyn std::error::Error>> {
            let path = config_path();
            fs::create_dir_all(path.parent().unwrap())?;

            let tmp = path.with_extension("tmp");
            fs::write(&tmp, serde_json::to_vec_pretty(&config)?)?;
            fs::rename(tmp, path)?;

            Ok(())
        })();

        if let Err(e) = result {
            self.slots[self.active].append(&format!("\n[Settings error] {e}\n"));
        }
    }

    fn duplicate(&self, index: usize, path: &str) -> bool {
        let real = target(path);

        self.slots.iter().enumerate().any(|(i, slot)| {
            i != index
                && !slot.config.path.is_empty()
                && (slot.config.path == path
                    || (real.is_some() && target(&slot.config.path) == real))
        })
    }

    fn reconcile(&mut self) {
        for i in 0..SLOT_COUNT {
            let path = self.slots[i].config.path.clone();
            let present = target(&path).is_some();
            let duplicate = self.duplicate(i, &path);
            let slot = &mut self.slots[i];

            if let Some(session) = &slot.session {
                if (!slot.config.reconnect || !present) && !slot.stopping {
                    let _ = session.tx.send(Command::Disconnect);
                    slot.stopping = true;
                    slot.status = "Disconnecting".into();
                }

                continue;
            }

            if path.is_empty() {
                slot.status = "Disconnected".into();
            } else if !slot.config.reconnect {
                slot.status = "Disconnected".into();
            } else if !present {
                slot.status = "Waiting for port".into();
                slot.blocked = false;
            } else if duplicate {
                slot.status = "Port already assigned".into();
            } else if !slot.blocked {
                slot.status = "Connecting".into();

                slot.session = Some(worker(path, slot.config.effective_baud()));
            }
        }
    }

    fn poll(&mut self) {
        for slot in &mut self.slots {
            let mut closed = None;

            if let Some(session) = &slot.session {
                let mut events = Vec::new();

                for _ in 0..64 {
                    match session.rx.try_recv() {
                        Ok(event) => events.push(event),
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            closed = Some("Connection closed".into());
                            break;
                        }
                    }
                }

                for event in events {
                    match event {
                        Event::Connected => {
                            if !slot.stopping {
                                slot.status = "Connected".into();
                            }
                        }
                        Event::Data(text) => slot.append(&text),
                        Event::Closed(error) => {
                            closed = Some(error);
                        }
                    }
                }
            }

            if let Some(error) = closed {
                slot.session = None;
                slot.stopping = false;

                if !slot.config.reconnect {
                    slot.status = "Disconnected".into();
                } else if target(&slot.config.path).is_none() {
                    slot.status = "Waiting for port".into();
                    slot.blocked = false;
                } else if !error.is_empty() {
                    slot.append(&format!("\n[Error] {error}\n"));
                    slot.status = "Error".into();
                    slot.blocked = true;
                } else {
                    slot.status = "Waiting for port".into();
                }
            }
        }
    }

    fn sync_choice(&self, ui: &MainWindow) {
        let draft = ui.get_serial_draft();

        let index = if draft.is_empty() {
            0
        } else {
            self.choices
                .iter()
                .position(|p| p == draft.as_str())
                .map(|i| i as i32)
                .unwrap_or(-1)
        };

        ui.set_serial_choice_index(index);
    }

    fn sync_editor(&self, ui: &MainWindow) {
        ui.set_serial_draft(self.slots[self.active].config.path.clone().into());

        self.sync_choice(ui);
    }

    fn scan(&mut self, ui: &MainWindow) {
        let mut choices = available();

        for slot in &self.slots {
            let path = &slot.config.path;
            if !path.is_empty() && !choices.contains(path) {
                choices.push(path.clone());
            }
        }

        choices[1..].sort();

        if choices != self.choices {
            ui.set_serial_choices(ModelRc::new(VecModel::from(
                choices
                    .iter()
                    .map(|p| slint::SharedString::from(p.as_str()))
                    .collect::<Vec<_>>(),
            )));

            self.choices = choices;
            self.sync_choice(ui);
        }

        self.reconcile();
    }

    fn publish(&mut self, ui: &MainWindow) {
        let labels = self
            .slots
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let name = if s.config.path.is_empty() {
                    "Disabled".into()
                } else if let Some(path) = target(&s.config.path) {
                    path.file_name().unwrap().to_string_lossy().into_owned()
                } else {
                    "Offline".into()
                };

                format!("{}: {}", i + 1, name)
            })
            .collect::<Vec<_>>();

        if labels != self.labels {
            ui.set_serial_ports(ModelRc::new(VecModel::from(
                labels
                    .iter()
                    .enumerate()
                    .map(|(i, name)| SerialTab {
                        index: i as i32,
                        name: name.clone().into(),
                    })
                    .collect::<Vec<_>>(),
            )));

            self.labels = labels;
        }

        let slot = &self.slots[self.active];

        ui.set_serial_active_index(self.active as i32);
        ui.set_serial_status(slot.status.clone().into());
        ui.set_serial_wanted(slot.config.reconnect);
        ui.set_serial_assigned(!slot.config.path.is_empty());
        ui.set_serial_connected(slot.status == "Connected");
        ui.set_serial_busy(matches!(
            slot.status.as_str(),
            "Connecting" | "Disconnecting"
        ));
        ui.set_serial_baud_index(
            BAUD_RATES
                .iter()
                .position(|v| *v == slot.config.effective_baud())
                .unwrap_or(16) as i32,
        );

        if ui.get_serial_log().as_str() != slot.log {
            ui.set_serial_log(slot.log.clone().into());
        }
    }
}

pub fn attach(ui: &MainWindow) -> Timer {
    ui.set_serial_baud_rates(ModelRc::new(VecModel::from(
        BAUD_RATES
            .iter()
            .map(|rate| slint::SharedString::from(rate.to_string()))
            .collect::<Vec<_>>(),
    )));

    let state = Rc::new(RefCell::new(State::load()));

    {
        let mut s = state.borrow_mut();
        s.scan(ui);
        s.sync_editor(ui);
        s.publish(ui);
    }

    let s = state.clone();
    let weak = ui.as_weak();

    ui.on_serial_select(move |index| {
        if let Some(ui) = weak.upgrade() {
            let mut s = s.borrow_mut();
            s.active = index.clamp(0, SLOT_COUNT as i32 - 1) as usize;
            ui.set_serial_command("".into());
            s.sync_editor(&ui);
            s.save();
            s.publish(&ui);
        }
    });

    let weak = ui.as_weak();

    ui.on_serial_pick(move |value| {
        if let Some(ui) = weak.upgrade() {
            match value.as_str() {
                "Disabled" => ui.set_serial_draft("".into()),
                _ => ui.set_serial_draft(value),
            }
        }
    });
    let s = state.clone();
    let weak = ui.as_weak();

    ui.on_serial_toggle(move |enabled| {
        if let Some(ui) = weak.upgrade() {
            let mut s = s.borrow_mut();
            let i = s.active;

            let draft = ui.get_serial_draft().trim().to_string();
            let path = if draft.is_empty() || draft == "Disabled" {
                String::new()
            } else {
                preferred_path(&draft)
            };

            if enabled {
                if path.is_empty() {
                    s.slots[i].append("\n[Error] Choose a serial port first\n");
                    s.slots[i].config.reconnect = false;
                } else if !path.starts_with("/dev/") {
                    s.slots[i].append("\n[Error] Expected a /dev/ path\n");
                    s.slots[i].config.reconnect = false;
                } else if s.duplicate(i, &path) {
                    s.slots[i].append("\n[Error] Port already assigned\n");
                    s.slots[i].config.reconnect = false;
                } else {
                    let slot = &mut s.slots[i];

                    if slot.config.path != path {
                        slot.log.clear();
                    }

                    slot.config.path = path;
                    slot.config.reconnect = true;
                    slot.blocked = false;
                }
            } else {
                let slot = &mut s.slots[i];
                slot.config.reconnect = false;
                slot.blocked = false;
            }

            s.save();
            s.scan(&ui);
            s.sync_editor(&ui);
            s.reconcile();
            s.publish(&ui);
        }
    });

    let s = state.clone();

    ui.on_serial_baud_changed(move |index| {
        let mut s = s.borrow_mut();
        let i = s.active;

        if !s.slots[i].config.reconnect && s.slots[i].session.is_none() {
            s.slots[i].config.baud_rate = BAUD_RATES.get(index as usize).copied().unwrap_or(115200);
            s.save();
        }
    });

    let s = state.clone();

    ui.on_serial_send(move |text| {
        let s = s.borrow();
        let slot = &s.slots[s.active];

        slot.session
            .as_ref()
            .filter(|_| slot.status == "Connected")
            .is_some_and(|session| session.tx.send(Command::Send(format!("{text}\n"))).is_ok())
    });

    let s = state.clone();
    let weak = ui.as_weak();

    ui.on_serial_clear(move || {
        if let Some(ui) = weak.upgrade() {
            let mut s = s.borrow_mut();
            let i = s.active;
            s.slots[i].log.clear();
            s.publish(&ui);
        }
    });

    let timer = Timer::default();
    let weak = ui.as_weak();
    let mut ticks = 0u32;

    timer.start(TimerMode::Repeated, Duration::from_millis(100), move || {
        if let Some(ui) = weak.upgrade() {
            let mut s = state.borrow_mut();
            s.poll();

            ticks += 1;

            if ticks >= 20 {
                ticks = 0;
                s.scan(&ui);
            }

            s.publish(&ui);
        }
    });

    timer
}
