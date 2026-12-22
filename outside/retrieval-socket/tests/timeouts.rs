use std::io::Read as _;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

fn spread(mut micros: Vec<u128>) -> String {
    micros.sort_unstable();
    let at = |share: usize| micros[(micros.len() - 1) * share / 100];
    format!(
        "least {} median {} p90 {} greatest {} us",
        micros[0],
        at(50),
        at(90),
        micros[micros.len() - 1]
    )
}

#[test]
fn a_socket_receive_timeout_lasts_at_least_its_length() {
    let (mut reader, _writer) = UnixStream::pair().expect("a socket pair");
    for millis in [1_u64, 5, 10, 20, 21] {
        let asked = Duration::from_millis(millis);
        reader
            .set_read_timeout(Some(asked))
            .expect("the socket takes a timeout");
        let mut waits = Vec::new();
        for play in 0..60_u64 {
            std::thread::sleep(Duration::from_micros(play * 337 % 10_000));
            let began = Instant::now();
            let read = reader.read(&mut [0_u8; 8]);
            assert!(read.is_err(), "no byte arrives");
            waits.push(began.elapsed().as_micros());
        }
        eprintln!("timeout {millis} ms, 60 reads: {}", spread(waits.clone()));
        let least = waits.iter().min().copied().unwrap_or(0);
        assert!(least >= asked.as_micros(), "{least}");
    }
}
