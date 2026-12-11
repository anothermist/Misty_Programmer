use probe_rs::probe::list::Lister;

fn main() {
    let lister = Lister::new();
    let probes = lister.list_all();

    println!("Detected probes: {}", probes.len());

    for info in probes {
        println!("\n{info:#?}");

        match info.open() {
            Ok(_) => println!("Access: OK"),
            Err(error) => println!("Access error: {error}"),
        }
    }
}
