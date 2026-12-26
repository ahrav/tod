use std::convert::Infallible;
use std::io::{self, BufReader, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::num::NonZeroU16;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use tod_listener_https::{framing, read_head};

use super::{BODY_MAX, read_answer, write_call};

const OK: &str = "200 OK";
const REFUSED: (&str, &str) = (
    "400 Bad Request",
    r#"{"type":"error","error":{"type":"invalid_request_error","message":"The request is refused."}}"#,
);
const TOO_LARGE: (&str, &str) = (
    "413 Content Too Large",
    r#"{"type":"error","error":{"type":"request_too_large","message":"The request is too large."}}"#,
);

pub fn link_listener(port: Option<NonZeroU16>) -> io::Result<(TcpListener, u16)> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port.map_or(0, NonZeroU16::get)))?;
    let port = listener.local_addr()?.port();
    Ok((listener, port))
}

/// `serve` answers one connection at a time. A second thread reads answer frames from `input` and calls
/// `outside` when it reads the input's end, a fault, or an answer while no call is outstanding.
pub fn serve(
    listener: &TcpListener,
    input: impl Read + Send + 'static,
    output: &Mutex<impl Write>,
    outside: impl FnOnce() + Send + 'static,
) -> io::Result<Infallible> {
    let outstanding = Arc::new(AtomicBool::new(false));
    let (place, answers) = mpsc::sync_channel(1);
    let marked = Arc::clone(&outstanding);
    thread::Builder::new().spawn(move || {
        hand_over(input, &marked, &place);
        outside();
    })?;
    let call = |body: &[u8]| -> io::Result<Vec<u8>> {
        let mut output = output.lock().unwrap_or_else(PoisonError::into_inner);
        // `hand_over` can read the answer before `write_call` returns.
        outstanding.store(true, Ordering::Release);
        write_call(&mut *output, body)?;
        drop(output);
        let answer = answers.recv();
        answer.map_err(|_| io::ErrorKind::BrokenPipe.into())
    };
    loop {
        let (stream, _) = listener.accept()?;
        exchange(&stream, call)?;
    }
}

fn hand_over(mut input: impl Read, outstanding: &AtomicBool, place: &SyncSender<Vec<u8>>) {
    while let Ok(answer) = read_answer(&mut input) {
        if !outstanding.swap(false, Ordering::AcqRel) || place.send(answer).is_err() {
            return;
        }
    }
}

fn exchange(stream: &TcpStream, call: impl Fn(&[u8]) -> io::Result<Vec<u8>>) -> io::Result<()> {
    const BOUND: u64 = BODY_MAX as u64;
    let mut reader = BufReader::new(stream);
    let head = read_head(&mut reader).ok();
    let length = head.as_ref().and_then(|head| framing(head).ok());
    let asked = head.is_some_and(|head| head.method() == "POST" && head.target() == "/messages");
    let (status, document) = match (asked, length) {
        (true, Some(length @ 1..=BOUND)) => {
            let mut body = vec![0; length as usize];
            reader.read_exact(&mut body)?;
            let _ = answer(stream, OK, &call(&body)?);
            return Ok(());
        }
        (true, Some(length)) if length > BOUND => TOO_LARGE,
        _ => REFUSED,
    };
    let mut unread = reader.take(length.unwrap_or(u64::MAX));
    let _ = answer(stream, status, document.as_bytes())
        .and_then(|()| stream.shutdown(Shutdown::Write))
        .and_then(|()| io::copy(&mut unread, &mut io::sink()));
    Ok(())
}

fn answer(mut stream: &TcpStream, status: &str, body: &[u8]) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)
}
