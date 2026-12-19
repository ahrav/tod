use retrieval_wire::rows::rows;
use retrieval_wire::tell::{At, Told, masked, pairs, seen};

fn main() {
    for seen in seen() {
        let (narrow, wide) = match &seen.reply {
            Some(reply) => {
                let reply = masked(reply);
                (format!("{:?}", rows(&reply)), format!("{reply:?}"))
            }
            None => ("no reply".to_owned(), "no reply".to_owned()),
        };
        println!(
            "seen\t{:?}\t{}\trows {narrow}\twide {wide}",
            seen.at, seen.failure
        );
    }
    let pairs = pairs();
    for pair in &pairs {
        println!(
            "pair\t{:?}\t{}\t{}\trows {:?}\twide {:?}",
            pair.at, pair.left, pair.right, pair.rows, pair.wide
        );
    }
    for at in [At::Bind, At::Find, At::Read] {
        let of = |told: Told, wide: bool| {
            let counted = |pair: &&retrieval_wire::tell::Pair| {
                pair.at == at && told == if wide { pair.wide } else { pair.rows }
            };
            pairs.iter().filter(counted).count()
        };
        println!(
            "count\t{at:?}\tpairs {}\trows same {} silent {}\twide same {} silent {}",
            pairs.iter().filter(|pair| pair.at == at).count(),
            of(Told::Same, false),
            of(Told::Silent, false),
            of(Told::Same, true),
            of(Told::Silent, true)
        );
    }
}
