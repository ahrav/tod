//! `QUIT` exits before the reply write; `serve_control` attempts one reply write for every other frame it reads.

use std::collections::BTreeSet;
use std::os::unix::net::UnixStream;

use retrieval_port::flaw::Flaw;
use retrieval_port::frames::{In, Out};
use retrieval_port::provider::{Id, Provider};

use crate::link::write_frame;
use crate::served::{Shared, locked, read_frame};

pub const RECORD: u8 = 0x20;
pub const DELETE: u8 = 0x21;
pub const HIDE: u8 = 0x22;
pub const TAKE: u8 = 0x23;
pub const UP: u8 = 0x24;
pub const RESTART: u8 = 0x25;
pub const FAULT: u8 = 0x26;
pub const CLEAR: u8 = 0x27;
pub const ARM: u8 = 0x30;
pub const LOG: u8 = 0x31;
pub const TERM: u8 = 0x32;
pub const SKEW: u8 = 0x33;
pub const RESET: u8 = 0x34;
pub const EARLIER: u8 = 0x35;
pub const QUIT: u8 = 0x3f;

fn apply(shared: &Shared, frame: &[u8]) -> Option<Out> {
    let mut frame = In(frame);
    let mut served = locked(shared);
    let out = Out::tag(0);
    let tag = frame.byte()?;
    let placed = |frame: &mut In<'_>| Some((frame.id()?, frame.text()?, frame.text()?));
    match tag {
        RECORD => {
            let (workspace, source, key) = placed(&mut frame)?;
            let text = frame.bytes()?.to_vec();
            let readers: BTreeSet<Id> = (0..frame.word()?)
                .map(|_| frame.id())
                .collect::<Option<_>>()?;
            let provenance = frame.text()?;
            let provider = &mut served.provider;
            let made = provider.record(workspace, &source, &key, &text, readers, &provenance);
            return Some(out.text(&made));
        }
        DELETE => {
            let (workspace, source, key) = placed(&mut frame)?;
            served.provider.delete(workspace, &source, &key);
        }
        HIDE => {
            let (workspace, principal) = (frame.id()?, frame.id()?);
            let (source, key) = (frame.text()?, frame.text()?);
            served.provider.hide(workspace, principal, &source, &key);
        }
        TAKE => {
            let (workspace, principal, source) = (frame.id()?, frame.id()?, frame.text()?);
            served.provider.take_source(workspace, principal, &source);
        }
        UP => served.provider.set_available(frame.byte()? == 1),
        RESTART => served.provider.restart(),
        FAULT => {
            let (workspace, source, fault) = (frame.id()?, frame.text()?, frame.byte()?);
            served.provider.fault(workspace, &source, fault);
        }
        CLEAR => {
            served.provider.clear_faults();
            served.armed.clear();
        }
        ARM => {
            let armed = (frame.byte()?, frame.byte()?, frame.long()?);
            served.armed.push_back(armed);
        }
        LOG => {
            let out = out.word(served.log.len() as u32);
            let logged = served.log.iter();
            return Some(logged.fold(out, |out, (tag, id)| out.byte(*tag).id(*id)));
        }
        TERM => served.provider.term = frame.long()?,
        SKEW => served.skew = frame.long()?.cast_signed(),
        EARLIER => served.provider.earlier = true,
        RESET => {
            served.provider = Provider::new(Flaw::None);
            served.armed.clear();
            served.last = None;
            served.log.clear();
        }
        QUIT => std::process::exit(0),
        _ => return None,
    }
    Some(out)
}

pub fn serve_control(shared: &Shared, mut stream: UnixStream) {
    while let Some(frame) = read_frame(&mut stream) {
        let reply = apply(shared, &frame).unwrap_or_else(|| Out::tag(1));
        if write_frame(&mut stream, &reply.0).is_err() {
            return;
        }
    }
}
