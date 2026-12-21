use crate::bytes::{In, Out};
use crate::wire::Tick;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Control {
    Make {
        other_ids: bool,
        lacks_for: Option<&'static str>,
        third: bool,
    },
    Lay(u64),
    Clear,
    Delays(Vec<Tick>),
    Term(Option<Tick>),
    State,
    ExitAt(u64),
    Revoke(&'static str, &'static str),
    LayMore(u64),
    DenyAt(u32, &'static str),
}

pub fn control_into(control: &Control) -> Vec<u8> {
    let mut out = Out::default();
    match control {
        Control::Make {
            other_ids,
            lacks_for,
            third,
        } => {
            out.byte(0);
            out.byte(u8::from(*other_ids));
            out.byte(u8::from(lacks_for.is_some()));
            out.text(lacks_for.unwrap_or_default());
            out.byte(u8::from(*third));
        }
        Control::Lay(seed) => {
            out.byte(1);
            out.word(*seed);
        }
        Control::Clear => out.byte(2),
        Control::Delays(delays) => {
            out.byte(3);
            out.word(delays.len() as u64);
            for delay in delays {
                out.word(*delay);
            }
        }
        Control::Term(term) => {
            out.byte(4);
            out.maybe(*term);
        }
        Control::State => out.byte(5),
        Control::Revoke(principal, source) => {
            out.byte(7);
            out.text(principal);
            out.text(source);
        }
        Control::ExitAt(requests) => {
            out.byte(6);
            out.word(*requests);
        }
        Control::LayMore(seed) => {
            out.byte(8);
            out.word(*seed);
        }
        Control::DenyAt(at, source) => {
            out.byte(9);
            out.word(u64::from(*at));
            out.text(source);
        }
    }
    out.0
}

pub fn control_from(body: &[u8]) -> Option<Control> {
    let mut bytes = In(body);
    let control = match bytes.byte()? {
        0 => {
            let other_ids = bytes.byte()? == 1;
            let (stated, name) = (bytes.byte()?, bytes.text()?);
            Control::Make {
                other_ids,
                lacks_for: (stated == 1).then_some(name),
                third: bytes.byte()? == 1,
            }
        }
        1 => Control::Lay(bytes.word()?),
        2 => Control::Clear,
        3 => {
            let count = bytes.count()?;
            let delays: Option<Vec<Tick>> = (0..count).map(|_| bytes.word()).collect();
            Control::Delays(delays?)
        }
        4 => Control::Term(bytes.maybe()?),
        5 => Control::State,
        6 => Control::ExitAt(bytes.word()?),
        7 => Control::Revoke(bytes.text()?, bytes.text()?),
        8 => Control::LayMore(bytes.word()?),
        9 => Control::DenyAt(bytes.word()? as u32, bytes.text()?),
        _ => return None,
    };
    bytes.is_empty().then_some(control)
}
