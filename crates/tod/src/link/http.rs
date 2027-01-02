use std::convert::Infallible;
use std::io::{self, BufReader, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::num::{NonZeroU16, NonZeroU32};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use tod_listener_https::{framing, read_head};

use super::shape::{Shaped, shaped};
use super::stream::{events, withheld};
use super::{BODY_MAX, read_answer, write_call};

const OK: &str = "200 OK";
const WHOLE: &str = "application/json";
const EVENTS: &str = "text/event-stream";
const REFUSED: (&str, &str) = (
    "400 Bad Request",
    r#"{"type":"error","error":{"type":"invalid_request_error","message":"The request is refused."}}"#,
);
const WITHHELD: &str = "422 Unprocessable Entity";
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
    let accept = || listener.accept().map(|(stream, _)| stream);
    serve_within(None, accept, input, output, outside)
}

pub fn serve_within(
    limit: Option<NonZeroU32>,
    accept: impl Fn() -> io::Result<TcpStream>,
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
        exchange(&accept()?, limit, call)?;
    }
}

fn hand_over(mut input: impl Read, outstanding: &AtomicBool, place: &SyncSender<Vec<u8>>) {
    while let Ok(answer) = read_answer(&mut input) {
        if !outstanding.swap(false, Ordering::AcqRel) || place.send(answer).is_err() {
            return;
        }
    }
}

fn exchange(
    stream: &TcpStream,
    limit: Option<NonZeroU32>,
    call: impl Fn(&[u8]) -> io::Result<Vec<u8>>,
) -> io::Result<()> {
    const BOUND: u64 = BODY_MAX as u64;
    let mut reader = BufReader::new(stream);
    let head = read_head(&mut reader).ok();
    let length = head.as_ref().and_then(|head| framing(head).ok());
    let asked = head.is_some_and(|head| head.method() == "POST" && head.target() == "/messages");
    let ((status, document), unread) = match (asked, length) {
        (true, Some(length @ 1..=BOUND)) => {
            let mut body = vec![0; length as usize];
            reader.read_exact(&mut body)?;
            match admitted(body, limit) {
                Ok(Shaped { body, streamed }) => 'judged: {
                    let whole = call(&body)?;
                    if let Some(document) = limit.and_then(|_| withheld(&whole)) {
                        break 'judged ((WITHHELD, document), 0);
                    }
                    let made = streamed.then(|| events(&whole)).flatten();
                    let _ = match made {
                        Some(made) => answer(stream, OK, EVENTS, made.as_bytes()),
                        None => answer(stream, OK, WHOLE, &whole),
                    };
                    return Ok(());
                }
                Err(refusal) => (refusal, 0),
            }
        }
        (true, Some(length)) if length > BOUND => (TOO_LARGE, length),
        _ => (REFUSED, length.unwrap_or(u64::MAX)),
    };
    let _ = answer(stream, status, WHOLE, document.as_bytes())
        .and_then(|()| stream.shutdown(Shutdown::Write))
        .and_then(|()| io::copy(&mut reader.take(unread), &mut io::sink()));
    Ok(())
}

fn admitted(
    body: Vec<u8>,
    limit: Option<NonZeroU32>,
) -> Result<Shaped, (&'static str, &'static str)> {
    let Some(limit) = limit else {
        let streamed = false;
        return Ok(Shaped { body, streamed });
    };
    let framed = shaped(&body, limit).ok_or(REFUSED)?;
    let fits = framed.body.len() <= BODY_MAX;
    fits.then_some(framed).ok_or(TOO_LARGE)
}

fn answer(mut stream: &TcpStream, status: &str, kind: &str, body: &[u8]) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: {kind}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)
}
