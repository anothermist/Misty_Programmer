use probe_rs::{
    Permissions,
    config::TargetSelector,
    probe::{WireProtocol, list::Lister},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let serial = "003000524600000A4E525738";

    let info = Lister::new()
        .list_all()
        .into_iter()
        .find(|p| p.serial_number.as_deref() == Some(serial))
        .ok_or("ST-Link not found")?;

    let mut probe = info.open()?;

    println!("Programmer: {}", probe.get_name());
    println!("Voltage: {:?}", probe.get_target_voltage());

    probe.select_protocol(WireProtocol::Swd)?;
    let speed = probe.set_speed(1000)?;

    println!("SWD speed: {speed} kHz");

    let session = probe.attach(TargetSelector::Auto, Permissions::default())?;

    println!("Target connected");
    println!("Architecture: {:?}", session.architecture());
    println!("Cores: {:?}", session.list_cores());
    println!("Target: {:#?}", session.target());

    Ok(())
}
