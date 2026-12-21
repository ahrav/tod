use std::os::unix::net::UnixListener;
use std::path::PathBuf;

use retrieval_socket::control::serve_control;
use retrieval_socket::served::{serve_data, shared};

fn main() {
    let dir = PathBuf::from(std::env::args().nth(1).expect("the socket directory"));
    let listen = |name: &str| {
        let path = dir.join(name);
        let _ = std::fs::remove_file(&path);
        UnixListener::bind(&path).expect("the socket binds")
    };
    let (data, control) = (listen("data.sock"), listen("control.sock"));
    let state = shared();
    let controlled = state.clone();
    std::thread::spawn(move || {
        for stream in control.incoming().flatten() {
            let state = controlled.clone();
            std::thread::spawn(move || serve_control(&state, stream));
        }
    });
    for stream in data.incoming().flatten() {
        let state = state.clone();
        std::thread::spawn(move || serve_data(&state, stream));
    }
}
