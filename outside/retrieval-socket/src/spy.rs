use tod_core::ports::retrieval::{
    BindAnswer, BindRequest, FindAnswer, FindRequest, ReadAnswer, ReadRequest, Reply, Retrieval,
};

pub struct Spy<P>(pub P);

fn told<T: std::fmt::Debug>(word: &str, reply: Reply<T>) -> Reply<T> {
    let at = crate::served::wall_ms();
    let text = format!("{reply:?}");
    let thread = std::thread::current().id();
    eprintln!("{thread:?}\t{at}\t{word}\t{}", &text[..text.len().min(400)]);
    reply
}

impl<P: Retrieval> Retrieval for Spy<P> {
    fn bind(&self, request: &BindRequest) -> Reply<BindAnswer> {
        told("bind", self.0.bind(request))
    }

    fn find(&self, request: &FindRequest) -> Reply<FindAnswer> {
        told("find", self.0.find(request))
    }

    fn read(&self, request: &ReadRequest) -> Reply<ReadAnswer> {
        told("read", self.0.read(request))
    }
}
