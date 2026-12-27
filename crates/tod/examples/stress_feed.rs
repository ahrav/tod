use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, pem::PemObject};
use serde_json::json;

type Error = Box<dyn std::error::Error>;

fn client(fixture: &Path) -> Result<Arc<rustls::ClientConfig>, Error> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from_pem_file(fixture.join("server.pem"))?)?;
    #[expect(deprecated, reason = "the sender uses the listener's ring provider")]
    let provider = rustls::crypto::ring::default_provider();
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_client_auth_cert(
            vec![CertificateDer::from_pem_file(fixture.join("front.pem"))?],
            PrivateKeyDer::from_pem_file(fixture.join("front.key"))?,
        )?;
    Ok(Arc::new(config))
}

fn send(
    endpoint: &Path,
    config: &Arc<rustls::ClientConfig>,
    id: &str,
) -> (Option<u16>, &'static str) {
    let address = fs::read_to_string(endpoint)
        .ok()
        .and_then(|s| s.trim().parse::<SocketAddr>().ok());
    let Some(address) = address.filter(|a| a.ip().is_loopback()) else {
        return (None, "unsent");
    };
    let timeout = Duration::from_secs(1);
    let Ok(socket) = TcpStream::connect_timeout(&address, timeout) else {
        return (None, "unsent");
    };
    let exchange = || -> Result<u16, Error> {
        socket.set_nodelay(true)?;
        socket.set_write_timeout(Some(timeout))?;
        socket.set_read_timeout(Some(timeout))?;
        let tls =
            rustls::ClientConnection::new(config.clone(), ServerName::try_from("localhost")?)?;
        let mut stream = rustls::StreamOwned::new(tls, socket);
        let body = json!({"v":1,"feed":"mail","id":id,"body":"scratch feed"}).to_string();
        let request = format!(
            "POST /v1/intake HTTP/1.1\r\nHost: localhost\r\nx-tod-principal: scratch\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(request.as_bytes())?;
        stream.flush()?;
        let mut status = String::new();
        BufReader::new(stream.take(512)).read_line(&mut status)?;
        status
            .strip_suffix("\r\n")
            .and_then(|s| s.strip_prefix("HTTP/1.1 "))
            .and_then(|s| s.split_once(' '))
            .and_then(|(code, _)| code.parse().ok())
            .ok_or_else(|| "status line".into())
    };
    match exchange() {
        Ok(code) => (Some(code), "reply"),
        Err(_) => (None, "unknown"),
    }
}

fn main() -> Result<(), Error> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [fixture, endpoint, prefix, rate, seconds, copies] = args.as_slice() else {
        return Err("usage: stress_feed FIXTURE ENDPOINT_FILE PREFIX POSTS_PER_SECOND SECONDS POSTS_PER_KEY".into());
    };
    let (rate, seconds, copies): (u64, u64, u64) =
        (rate.parse()?, seconds.parse()?, copies.parse()?);
    if !(1..=400).contains(&rate)
        || !(1..=300).contains(&seconds)
        || ![1, 4].contains(&copies)
        || prefix.is_empty()
        || prefix.len() > 32
        || !prefix
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err("expected 1..400 posts/s, 1..300 s, 1 or 4 posts/key and an alphanumeric or hyphen prefix".into());
    }
    let endpoint = Path::new(endpoint);
    let config = &client(Path::new(fixture))?;
    const LANES: usize = 16;
    let period = Duration::from_nanos(1_000_000_000 / rate);
    let start = Instant::now();
    std::thread::scope(|scope| {
        for lane in 0..LANES as u64 {
            scope.spawn(move || {
                for n in (lane..rate * seconds).step_by(LANES) {
                    let due = Duration::from_nanos(n * 1_000_000_000 / rate);
                    std::thread::sleep(due.saturating_sub(start.elapsed()));
                    let issued = start.elapsed();
                    let id = format!("{prefix}-{}", n / copies);
                    let (status, result) = if issued.saturating_sub(due) >= period {
                        (None, "late")
                    } else {
                        send(endpoint, config, &id)
                    };
                    let row = json!({
                        "n": n, "id": id, "due_us": due.as_micros() as u64,
                        "issue_us": issued.as_micros() as u64, "done_us": start.elapsed().as_micros() as u64,
                        "status": status, "result": result
                    });
                    println!("{row}");
                }
            });
        }
    });
    Ok(())
}
