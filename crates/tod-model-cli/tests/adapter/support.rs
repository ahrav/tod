use std::num::NonZeroU64;
use std::sync::{Arc, Mutex};

use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::model_access::{ModelAccess, ModelAnswer, ModelError, ProviderRequest};
use tod_core::records::{CorrelationId, ModelVersion, Timestamp};
use tod_model_cli::{Client, Ending, Exchange, ModelCli, Values};

pub const LIMIT: u32 = 16;
pub const REGIONS: [&str; 2] = ["region-a", "region-b"];
pub const NEEDED: &str = r#"{"anthropic_version":"bedrock-2023-05-31","max_tokens":16,"messages":[{"role":"user","content":"hi"}]}"#;
pub const ANSWER: &str = r#"{ "id": "answer-1", "usage": {"output_tokens": 5, "input_tokens": 2},
  "stop_reason": "end_turn", "content": [{"type": "text", "text": "ok"}] }
"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub region: String,
    pub model: String,
    pub body: Vec<u8>,
}

type Hook = Box<dyn FnOnce() + Send>;

struct State {
    sent: Vec<Sent>,
    exchange: Exchange,
    hook: Option<Hook>,
}

#[derive(Clone)]
pub struct Scripted(Arc<Mutex<State>>);

impl Scripted {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(State {
            sent: Vec::new(),
            exchange: answered(ANSWER),
            hook: None,
        })))
    }

    pub fn ends(&self, exchange: Exchange) {
        self.0.lock().unwrap().exchange = exchange;
    }

    pub fn during_next(&self, hook: Hook) {
        self.0.lock().unwrap().hook = Some(hook);
    }

    pub fn sent(&self) -> Vec<Sent> {
        self.0.lock().unwrap().sent.clone()
    }
}

impl Client for Scripted {
    fn attempt(&self, region: &str, model: &ModelVersion, body: &[u8]) -> Exchange {
        let (exchange, hook) = {
            let mut state = self.0.lock().unwrap();
            state.sent.push(Sent {
                region: region.to_owned(),
                model: model.as_str().to_owned(),
                body: body.to_vec(),
            });
            (state.exchange.clone(), state.hook.take())
        };
        if let Some(hook) = hook {
            hook();
        }
        exchange
    }
}

pub fn answered(output: impl AsRef<[u8]>) -> Exchange {
    Exchange {
        ending: Ending::Exited(0),
        output: output.as_ref().to_vec(),
        error: Some(Vec::new()),
    }
}

pub fn values(regions: &[&str]) -> Values {
    Values {
        price_in: NonZeroU64::new(15_000).expect("a price"),
        price_out: NonZeroU64::new(75_000).expect("a price"),
        framing: 64,
        regions: regions.iter().map(|&region| region.to_owned()).collect(),
        budget: u64::MAX,
        window_ms: NonZeroU64::MIN,
    }
}

pub fn adapter(client: &Scripted, regions: &[&str]) -> ModelCli {
    let clock = InMemoryClock::ticking(Timestamp::from_millis(1));
    ModelCli::new(values(regions), Box::new(client.clone()), Arc::new(clock))
}

pub fn model() -> ModelVersion {
    ModelVersion::new("model-1").expect("a valid label")
}

pub fn id(draw: u128) -> CorrelationId {
    CorrelationId::mint(Timestamp::from_millis(1), draw).expect("time 1 lies inside the id range")
}

pub fn forward(adapter: &ModelCli, draw: u128, body: &[u8]) -> Result<ModelAnswer, ModelError> {
    let request = ProviderRequest {
        body,
        model: &model(),
        max_output: LIMIT,
    };
    adapter.forward(id(draw), &request)
}
