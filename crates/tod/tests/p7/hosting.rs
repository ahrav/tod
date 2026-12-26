use tod::link::{TurnEnd, write_call, write_end};

#[derive(Clone)]
pub struct Script {
    pub bodies: Vec<Vec<u8>>,
    pub document: String,
}

impl Script {
    pub fn frames(&self) -> Vec<u8> {
        let mut frames = Vec::new();
        for body in &self.bodies {
            write_call(&mut frames, body).expect("a call frame");
        }
        let document = self.document.as_bytes();
        write_end(&mut frames, TurnEnd::EndTurn, document).expect("an end frame");
        frames
    }
}

pub const REPLAY: &str = r#"{"act":"replay"}"#;

impl Script {
    pub fn asks_a_replay(&self) -> Self {
        Self {
            bodies: self.bodies.clone(),
            document: REPLAY.into(),
        }
    }
}
