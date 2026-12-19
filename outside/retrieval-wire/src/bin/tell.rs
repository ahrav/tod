use retrieval_wire::rows::rows;
use retrieval_wire::tell::{At, Pair, Told, masked, pairs, seen};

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
            "pair\t{:?}\t{}\t{}\trows {:?}\twide {:?}\ttwo {:?}",
            pair.at, pair.left, pair.right, pair.rows, pair.wide, pair.two
        );
    }
    for at in [At::Bind, At::Find, At::Read] {
        let here: Vec<&Pair> = pairs.iter().filter(|pair| pair.at == at).collect();
        let count =
            |of: fn(&Pair) -> Told, told: Told| here.iter().filter(|pair| of(pair) == told).count();
        println!(
            "count\t{at:?}\tpairs {}\tsilent {}\tsame: rows {}\twide {}\ttwo {}",
            here.len(),
            count(|pair| pair.rows, Told::Silent),
            count(|pair| pair.rows, Told::Same),
            count(|pair| pair.wide, Told::Same),
            count(|pair| pair.two, Told::Same)
        );
    }
}
