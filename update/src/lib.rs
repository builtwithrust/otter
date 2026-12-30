//! Updates from the program's own releases on GitHub: look for a newer version, check it is really ours, swap it in, restart.
//! No UI here. A tool implements `Host`, calls `start`, and shows the `Status` it gets.
mod release;
mod runner;
mod settings;

pub use release::{releases, Release, PUBLIC_KEY};
pub use runner::{clean_up, finish_update, start, Host, Status, Tool, Updater};
pub use settings::{Check, Install};
