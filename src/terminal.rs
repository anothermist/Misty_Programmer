use crate::MainWindow;

use portable_pty::{Child, CommandBuilder, PtySize, native_pty_system};

use slint::{ComponentHandle, Timer, TimerMode};

use slint_term::{
    Action, Shortcut, TerminalBinding,
    core::{Terminal, TerminalEvent, TerminalSize},
    install_window_input,
};

use std::{
    cell::RefCell,
    io::{Read, Write},
    rc::Rc,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub struct Session {
    timer: Timer,
    child: Rc<RefCell<Box<dyn Child + Send + Sync>>>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.timer.stop();

        let mut child = self.child.borrow_mut();

        if child.try_wait().ok().flatten().is_none() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub fn attach(ui: &MainWindow) -> Result<Session> {
    let size = TerminalSize::new(120, 40);

    let pair = native_pty_system().openpty(PtySize {
        cols: size.cols(),
        rows: size.rows(),
        pixel_width: 0,
        pixel_height: 0,
    })?;

    let mut cmd = CommandBuilder::new("/bin/bash");
    cmd.arg("-i");
    cmd.env("TERM", "xterm-256color");
    cmd.cwd(std::env::var("HOME")?);

    let child = Rc::new(RefCell::new(pair.slave.spawn_command(cmd)?));

    drop(pair.slave);

    let mut reader = pair.master.try_clone_reader()?;
    let mut writer = pair.master.take_writer()?;

    let (input_tx, input_rx) = mpsc::channel::<Vec<u8>>();
    let (output_tx, output_rx) = mpsc::sync_channel::<Vec<u8>>(64);

    thread::spawn(move || {
        while let Ok(bytes) = input_rx.recv() {
            if writer.write_all(&bytes).is_err() {
                break;
            }
        }
    });

    thread::spawn(move || {
        let mut buffer = [0u8; 8192];

        while let Ok(n) = reader.read(&mut buffer) {
            if n == 0 || output_tx.send(buffer[..n].to_vec()).is_err() {
                break;
            }
        }
    });

    let term = Arc::new(Mutex::new(Terminal::new(size)));
    let master = pair.master;
    let tx = input_tx.clone();

    let binding = Rc::new(RefCell::new(TerminalBinding::attach(
        term.clone(),
        move |action| match action {
            Action::Write(bytes) => {
                let _ = tx.send(bytes);
            }

            Action::Resize(size) => {
                let _ = master.resize(PtySize {
                    cols: size.cols(),
                    rows: size.rows(),
                    pixel_width: 0,
                    pixel_height: 0,
                });
            }

            Action::Error(e) => eprintln!("{e}"),
            _ => {}
        },
    )));

    let mut theme = slint_term::Theme::default();
    theme.background = 0x000000;
    theme.background_alpha = 255;
    binding.borrow_mut().set_theme(theme);

    binding.borrow_mut().set_font("JetBrains Mono", 18.0);
    binding.borrow_mut().focus(true);

    ui.set_terminal_bands(binding.borrow().model());
    ui.set_terminal_ready(true);

    let active = binding.clone();
    let weak = ui.as_weak();

    install_window_input(ui.window(), move || {
        let ui = weak.upgrade()?;

        if ui.get_active_tab() == 0 && ui.get_terminal_ready() {
            Some(active.clone())
        } else {
            None
        }
    });

    let view = binding.clone();
    let tx = input_tx.clone();

    ui.on_terminal_action(move |action| {
        let mut view = view.borrow_mut();
        view.focus(true);

        let bytes = match action.as_str() {
            "paste" => {
                view.action(Shortcut::Paste);
                return;
            }

            "clear" => vec![12],
            "interrupt" => vec![3],
            "eof" => vec![4],
            "escape" => vec![27],
            "tab" => vec![9],
            "quit" => vec![b'q'],
            _ => return,
        };

        let _ = tx.send(bytes);
    });

    let timer = Timer::default();
    let weak = ui.as_weak();
    let process = child.clone();

    timer.start(TimerMode::Repeated, Duration::from_millis(16), move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };

        {
            let mut term = term.lock().unwrap();

            for _ in 0..64 {
                let Ok(bytes) = output_rx.try_recv() else {
                    break;
                };

                term.feed(&bytes);
            }

            for event in term.drain_events() {
                if let TerminalEvent::Write(bytes) = event {
                    let _ = input_tx.send(bytes);
                }
            }
        }

        if ui.get_terminal_ready() && process.borrow_mut().try_wait().ok().flatten().is_some() {
            ui.set_terminal_ready(false);
            ui.set_terminal_error("Shell exited. Reopen Misty Programmer.".into());
        }

        let mut view = binding.borrow_mut();
        let visible = ui.get_active_tab() == 0;

        let focused = visible && ui.get_terminal_ready();

        if view.is_focused() != focused {
            view.focus(focused);
        }

        if !visible {
            return;
        }

        view.fit(
            ui.get_terminal_view_width(),
            ui.get_terminal_view_height(),
            ui.window().scale_factor(),
        );

        view.refresh();

        let (w, h) = view.cell_size();

        ui.set_terminal_cell_w(w);
        ui.set_terminal_cell_h(h);
    });

    Ok(Session { timer, child })
}
