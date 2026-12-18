use destination_dir::Durability;
use destination_dir::compare::{Counts, Directory, run};
use destination_dir::scratch::Scratch;
use destination_dir::sequence::Sequence;

#[test]
fn the_directory_answers_as_the_in_memory_adapter() {
    let mut total = Counts::default();
    let mut lines = Vec::new();
    for index in 0..400 {
        let scratch = Scratch::new("compare");
        let durability = [Durability::None, Durability::Full][index as usize % 2];
        let mut subject = Directory::create(&scratch.root(), durability);
        let (counts, differences) = run(&Sequence::new(11, index), &mut subject);
        total.add(counts);
        lines.extend(
            differences
                .into_iter()
                .map(|line| format!("sequence {index}: {line}")),
        );
    }
    println!("seed 11: 400 sequences, {total:?}");
    assert!(lines.is_empty(), "{}", lines.join("\n"));
    assert!(
        total.deliveries > 3000 && total.lookups > 3000 && total.reopens > 300,
        "{total:?}"
    );
}
