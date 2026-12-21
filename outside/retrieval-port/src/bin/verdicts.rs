use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, PoisonError};

use retrieval_port::flaw::Flaw;
use retrieval_port::set::{directory, load};
use retrieval_port::wire::Made;
use tod_core::ports::retrieval::conformance;

fn main() {
    let set = load(&directory()).expect("the six files load");
    let said = Arc::new(Mutex::new(String::new()));
    let heard = Arc::clone(&said);
    std::panic::set_hook(Box::new(move |info| {
        let text = info.payload().downcast_ref::<String>().cloned();
        let text = text.or_else(|| {
            info.payload()
                .downcast_ref::<&str>()
                .map(|text| (*text).to_owned())
        });
        *heard.lock().unwrap_or_else(PoisonError::into_inner) = text.unwrap_or_default();
    }));
    let (mut green, mut red) = (0, 0);
    for flaw in std::iter::once(&Flaw::None).chain(Flaw::ALL) {
        let made = Made::new(*flaw);
        let played = catch_unwind(AssertUnwindSafe(|| conformance(&made, &set)));
        let verdict = match &played {
            Ok(played) if played.not_played.is_empty() => "green".to_owned(),
            Ok(played) => format!("green with {} steps not played", played.not_played.len()),
            Err(_) => {
                let said = said.lock().unwrap_or_else(PoisonError::into_inner);
                format!("red\t{}", said.replace('\n', " "))
            }
        };
        if *flaw != Flaw::None {
            green += usize::from(played.is_ok());
            red += usize::from(played.is_err());
        }
        println!("{flaw:?}\t{}\t{verdict}", flaw.sentence());
    }
    println!("variants {}\tgreen {green}\tred {red}", Flaw::ALL.len());
}
