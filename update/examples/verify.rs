//! Before a release goes out: would an installed copy accept it? `verify <latest.json> <tool> <zip>`
use app_update::{releases, Release, PUBLIC_KEY};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let json = std::fs::read_to_string(&args[1]).expect("latest.json");
    let zip = std::fs::read(&args[3]).expect("zip");
    let accepted = Release::read(&json, &releases(&args[2]), &args[2]).and_then(|r| Ok((r.open(&zip, PUBLIC_KEY)?.len(), r.version)));
    match accepted {
        Ok((size, version)) => println!("{} accepts {version} ({size} bytes)", args[2]),
        Err(e) => {
            eprintln!("{} would refuse this release: {e}", args[2]);
            std::process::exit(1);
        }
    }
}
