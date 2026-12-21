use std::os::unix::net::UnixListener;
use std::path::PathBuf;

use retrieval_socket::relay::{Shared, control, pump};

fn main() {
    let dir = PathBuf::from(std::env::args().nth(1).expect("the socket directory"));
    let listen = |name: &str| {
        let path = dir.join(name);
        let _ = std::fs::remove_file(&path);
        UnixListener::bind(&path).expect("the socket binds")
    };
    let (data, controls) = (listen("relay.sock"), listen("relay-control.sock"));
    let state = Shared::default();
    let controlled = state.clone();
    std::thread::spawn(move || {
        for stream in controls.incoming().flatten() {
            let state = controlled.clone();
            std::thread::spawn(move || control(&state, stream));
        }
    });
    for stream in data.incoming().flatten() {
        let (state, provider) = (state.clone(), dir.join("data.sock"));
        std::thread::spawn(move || pump(&state, stream, &provider));
    }
}
