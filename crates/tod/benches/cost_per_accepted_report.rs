use std::{io, panic};

#[path = "../tests/p7/cost.rs"]
mod cost;
#[path = "../tests/p7/hosting.rs"]
mod hosting;
#[path = "../tests/p7/jobs.rs"]
#[allow(dead_code, reason = "the bench runs a part of the mounted world")]
mod jobs;
#[path = "../tests/p7/pairs.rs"]
#[allow(dead_code, reason = "the bench reads the cases of the pairs alone")]
mod pairs;
#[path = "../tests/p7/peer.rs"]
#[allow(dead_code, reason = "the bench runs a part of the mounted world")]
mod peer;
#[path = "../tests/p7/version.rs"]
#[allow(dead_code, reason = "the bench reads the worlds and no word")]
mod version;
#[path = "../tests/p7/world.rs"]
#[allow(dead_code, reason = "the bench runs a part of the mounted world")]
mod world;

fn main() {
    panic::set_hook(Box::new(|failure| {
        let text = failure.to_string().replace('\n', " ");
        eprintln!("the bench failed: {text}");
    }));
    let pairs = pairs::pairs();
    let cases = pairs.iter().flat_map(|pair| &pair.cases);
    cost::read(cases, &mut io::stdout().lock());
}
