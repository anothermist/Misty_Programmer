use crate::MainWindow;
use serde::{Deserialize, Serialize};
use slint::ComponentHandle;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const APP_ID: &str = "net.mistyhome.Programmer";

const STYLES: [&str; 15] = [
    "mono-light",
    "mono-dark",
    "purple",
    "blue",
    "indigo",
    "cyan",
    "teal",
    "green",
    "lime",
    "yellow",
    "orange",
    "red",
    "pink",
    "brown",
    "slate",
];

const SOUNDS: [&str; 3] = ["Default", "Click", "Chime"];

const AUDIO: [(&str, &[u8]); 3] = [
    (
        "default.wav",
        include_bytes!("../assets/sounds/default.wav"),
    ),
    ("click.wav", include_bytes!("../assets/sounds/click.wav")),
    ("chime.wav", include_bytes!("../assets/sounds/chime.wav")),
];

const ICONS: [&[u8]; 15] = [
    include_bytes!("../ui/assets/icons/mono-light.svg"),
    include_bytes!("../ui/assets/icons/mono-dark.svg"),
    include_bytes!("../ui/assets/icons/purple.svg"),
    include_bytes!("../ui/assets/icons/blue.svg"),
    include_bytes!("../ui/assets/icons/indigo.svg"),
    include_bytes!("../ui/assets/icons/cyan.svg"),
    include_bytes!("../ui/assets/icons/teal.svg"),
    include_bytes!("../ui/assets/icons/green.svg"),
    include_bytes!("../ui/assets/icons/lime.svg"),
    include_bytes!("../ui/assets/icons/yellow.svg"),
    include_bytes!("../ui/assets/icons/orange.svg"),
    include_bytes!("../ui/assets/icons/red.svg"),
    include_bytes!("../ui/assets/icons/pink.svg"),
    include_bytes!("../ui/assets/icons/brown.svg"),
    include_bytes!("../ui/assets/icons/slate.svg"),
];

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Preferences {
    enable_sounds: bool,
    enable_key_sounds: bool,
    key_sound: String,
    action_sound: String,
    app_icon: String,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            enable_sounds: true,
            enable_key_sounds: true,
            key_sound: "Click".into(),
            action_sound: "Default".into(),
            app_icon: "purple".into(),
        }
    }
}

fn config_dir() -> PathBuf {
    dirs::config_dir().unwrap().join("Misty/Programmer")
}

fn write_changed(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if fs::read(path).ok().as_deref() == Some(data) {
        return Ok(());
    }

    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    fs::write(&tmp, data)?;
    fs::rename(tmp, path)
}

fn sync_icon(index: usize) -> Result<()> {
    let data = dirs::data_dir().ok_or("Data directory not found")?;
    let icons = data.join("icons/hicolor/scalable/apps");
    fs::create_dir_all(&icons)?;

    let icon = icons.join(format!("{APP_ID}-{}.svg", STYLES[index]));
    write_changed(&icon, ICONS[index])?;

    let launcher = data.join("applications").join(format!("{APP_ID}.desktop"));
    let entry = fs::read_to_string(&launcher)?;

    let updated = entry
        .lines()
        .map(|line| {
            if line.starts_with("Icon=") {
                format!("Icon={}", icon.display())
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";

    write_changed(&launcher, updated.as_bytes())?;
    Ok(())
}

fn save(ui: &MainWindow) -> Result<()> {
    let index = ui.get_general_app_icon().clamp(0, 14) as usize;

    let prefs = Preferences {
        enable_sounds: ui.get_general_sounds(),
        enable_key_sounds: ui.get_general_key_sounds(),
        key_sound: SOUNDS[ui.get_general_key_sound().clamp(0, 2) as usize].into(),
        action_sound: SOUNDS[ui.get_general_sound().clamp(0, 2) as usize].into(),
        app_icon: STYLES[index].into(),
    };

    sync_icon(index)?;

    write_changed(
        &config_dir().join("settings.json"),
        &serde_json::to_vec_pretty(&prefs)?,
    )?;

    Ok(())
}

fn play(path: &Path) -> bool {
    ["paplay", "pw-play", "aplay"].iter().any(|program| {
        Command::new(program)
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

type SoundRequest = (usize, Option<slint::Weak<MainWindow>>);

#[derive(Clone)]
pub struct SoundPlayer(mpsc::SyncSender<SoundRequest>);

impl SoundPlayer {
    pub fn action(&self, ui: &MainWindow) {
        if ui.get_general_sounds() {
            let index = ui.get_general_sound().clamp(0, 2) as usize;
            let _ = self.0.try_send((index, None));
        }
    }
}

pub fn init(ui: &MainWindow) -> Result<SoundPlayer> {
    let dir = config_dir();
    let sounds = dir.join("sounds");
    fs::create_dir_all(&sounds)?;

    for (name, data) in AUDIO {
        write_changed(&sounds.join(name), data)?;
    }

    let prefs: Preferences = match fs::read(dir.join("settings.json")) {
        Ok(data) => serde_json::from_slice(&data)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Preferences::default(),
        Err(e) => return Err(e.into()),
    };

    ui.set_general_sounds(prefs.enable_sounds);
    ui.set_general_key_sounds(prefs.enable_key_sounds);
    ui.set_general_key_sound(
        SOUNDS
            .iter()
            .position(|v| *v == prefs.key_sound)
            .unwrap_or(1) as i32,
    );

    ui.set_general_sound(
        SOUNDS
            .iter()
            .position(|v| *v == prefs.action_sound)
            .unwrap_or(0) as i32,
    );

    ui.set_general_app_icon(
        STYLES
            .iter()
            .position(|v| *v == prefs.app_icon)
            .unwrap_or(2) as i32,
    );

    save(ui)?;

    let (tx, rx) = mpsc::sync_channel::<SoundRequest>(8);

    thread::spawn(move || {
        while let Ok((index, feedback)) = rx.recv() {
            let ok = play(&sounds.join(AUDIO[index].0));

            if let Some(weak) = feedback {
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    ui.set_general_status(
                        if ok {
                            "Sound test completed"
                        } else {
                            "Sound playback failed"
                        }
                        .into(),
                    );
                });
            }
        }
    });

    let weak = ui.as_weak();

    ui.on_save_general(move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_general_status(match save(&ui) {
                Ok(()) => "Settings saved".into(),
                Err(e) => format!("Save failed: {e}").into(),
            });
        }
    });

    let key_audio = tx.clone();
    let key_weak = ui.as_weak();

    ui.on_play_key_sound(move || {
        if let Some(ui) = key_weak.upgrade() {
            if ui.get_general_key_sounds() {
                let index = ui.get_general_key_sound().clamp(0, 2) as usize;
                let _ = key_audio.try_send((index, None));
            }
        }
    });

    let audio = tx.clone();
    let weak = ui.as_weak();

    ui.on_test_sound(move |key_sound| {
        if let Some(ui) = weak.upgrade() {
            let selected = if key_sound {
                ui.get_general_key_sound()
            } else {
                ui.get_general_sound()
            };
            let index = selected.clamp(0, 2) as usize;
            let result = audio.try_send((index, Some(ui.as_weak())));

            ui.set_general_status(match result {
                Ok(()) => "Playing sound...".into(),
                Err(e) => format!("Sound test failed: {e}").into(),
            });
        }
    });

    Ok(SoundPlayer(tx))
}
