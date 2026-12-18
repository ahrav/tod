use tod_core::ports::runner::{PeerMove, ScriptedPeer, SuiteScript};
use tod_core::records::ContentHash;
use tod_core::run::{RunReply, RunRequest};

use crate::{Peer, Replies, Requests};

fn idle_until_closed(replies: &Replies) {
    while replies.next().is_some() {}
}

pub fn hang() -> Peer {
    Box::new(|requests, replies| {
        idle_until_closed(&replies);
        drop(requests);
    })
}

pub fn plays(script: SuiteScript) -> Peer {
    match script {
        SuiteScript::Echo { asks } => {
            Box::new(move |requests, replies| echo(asks, &requests, &replies))
        }
        SuiteScript::AskThenHang => Box::new(|requests, replies| {
            if requests.ask(RunRequest::ModelCall(Vec::new())).is_ok() {
                idle_until_closed(&replies);
            }
        }),
    }
}

fn echo(asks: u32, requests: &Requests, replies: &Replies) {
    let mut request = RunRequest::ModelCall(Vec::new());
    let mut first = None;
    for number in 1.. {
        if requests.ask(request).is_err() {
            return;
        }
        let Some(reply) = replies.next() else {
            return;
        };
        let RunReply::Correlation(id) = reply else {
            return idle_until_closed(replies);
        };
        if number == asks && id == *first.get_or_insert(id) {
            return;
        }
        let digest = ContentHash::of(&id.to_bytes());
        request = RunRequest::ModelCall(digest.as_bytes().to_vec());
    }
}

pub fn scripted(mut peer: Box<dyn ScriptedPeer>) -> Peer {
    Box::new(move |requests, replies| {
        let mut step = peer.next(None);
        loop {
            match step {
                PeerMove::Ask(request) => {
                    if requests.ask(request).is_err() {
                        return;
                    }
                }
                PeerMove::Exit => return,
                PeerMove::Hang => return idle_until_closed(&replies),
            }
            let Some(reply) = replies.next() else {
                return;
            };
            step = peer.next(Some(&reply));
        }
    })
}
