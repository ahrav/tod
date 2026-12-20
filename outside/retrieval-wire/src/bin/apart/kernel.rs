use retrieval_wire::gate::counted::{Phase, Tally as Spent};
use retrieval_wire::seeded::apart::Out;

#[derive(Default)]
pub struct Kernel {
    steps: u64,
    failed: u64,
    unlike: u64,
    differ_made: u64,
    differ_made_at_check: u64,
    differ_made_moved: u64,
    spent: [Spent; 5],
    most_gets: u64,
    most_commits: u64,
}

fn same(left: &Out, right: &Out) -> bool {
    left.verdict == right.verdict && left.record == right.record
}

impl Kernel {
    pub fn weigh(&mut self, out: &Out, twin: &Out, made: Option<&Out>) {
        let extra = &out.extra;
        self.steps += 1;
        self.failed += extra.failed;
        self.unlike += u64::from(extra.unlike > 0);
        let (mut gets, mut commits) = (0, 0);
        for (at, spent) in extra.spent.iter().enumerate().take(4) {
            let sum = &mut self.spent[at];
            sum.gate_reads += spent.gate_reads;
            sum.gets += spent.gets;
            sum.pages += spent.pages;
            sum.commits += spent.commits;
            sum.refused += spent.refused;
            gets += spent.gets;
            commits += spent.commits;
        }
        self.most_gets = self.most_gets.max(gets);
        self.most_commits = self.most_commits.max(commits);
        let Some(made) = made else {
            return;
        };
        if !same(twin, made) {
            self.differ_made += 1;
            let checks = twin.extra.met[10] + twin.extra.met[16];
            self.differ_made_at_check += u64::from(checks > 0);
            self.differ_made_moved += u64::from(twin.extra.moved > 0);
        }
    }

    pub fn print(&self) {
        let rows = [
            (
                "steps whose call ended with an error of the kernel",
                self.failed,
            ),
            (
                "steps at whose end the store differs from the laid changes",
                self.unlike,
            ),
            (
                "in process, steps that differ from the same step over the made gate",
                self.differ_made,
            ),
            (
                "of those, steps with a failed check of the identity or the home rule",
                self.differ_made_at_check,
            ),
            (
                "of those, steps whose task row stands under the sibling scope or whose chain is narrowed at the end",
                self.differ_made_moved,
            ),
            ("the most gets of the store in one step", self.most_gets),
            ("the most commits in one step", self.most_commits),
        ];
        for (name, steps) in rows {
            println!("kernel\t{name}\t{steps}");
        }
        println!("cost\tphase\tgate reads\tgets\tpages\tcommits\tcommits refused\tsteps");
        for phase in &Phase::ALL[..4] {
            let spent = self.spent[*phase as usize];
            println!(
                "cost\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                phase.name(),
                spent.gate_reads,
                spent.gets,
                spent.pages,
                spent.commits,
                spent.refused,
                self.steps
            );
        }
    }
}
