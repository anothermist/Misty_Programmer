use crate::MainWindow;
use slint::{ModelRc, SharedString, VecModel};
use std::{fs, path::PathBuf};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const LIMIT: usize = 50;

fn path() -> PathBuf {
    dirs::config_dir()
        .unwrap()
        .join("Misty/Programmer/commands.json")
}

fn load() -> Result<Vec<String>> {
    match fs::read(path()) {
        Ok(data) => Ok(serde_json::from_slice(&data)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

fn publish(ui: &MainWindow, commands: &[String]) {
    let mut items = vec![SharedString::from("Last Commands")];

    items.extend(commands.iter().map(|s| SharedString::from(s.as_str())));

    ui.set_programmer_history(ModelRc::new(VecModel::from(items)));
}

pub fn init(ui: &MainWindow) -> Result<()> {
    publish(ui, &load()?);
    Ok(())
}

pub fn record(ui: &MainWindow, command: &str) -> Result<()> {
    let command = command.trim();

    if command.is_empty() {
        return Ok(());
    }

    let mut commands = load()?;

    commands.retain(|s| s != command);
    commands.insert(0, command.to_owned());
    commands.truncate(LIMIT);

    let path = path();
    fs::create_dir_all(path.parent().unwrap())?;

    let tmp = path.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(&commands)?)?;
    fs::rename(tmp, path)?;

    publish(ui, &commands);
    Ok(())
}
