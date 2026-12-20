use retrieval_wire::gate::Kind;
use retrieval_wire::gate::counted::{Phase, Tally as Spent};
use retrieval_wire::seeded::apart::Out;
use retrieval_wire::step::Verdict;

const COUNTED: [Phase; 5] = [
    Phase::Walk,
    Phase::Reread,
    Phase::Check,
    Phase::Expose,
    Phase::Lease,
];

#[derive(Default)]
pub struct Kernel {
    steps: u64,
    failed: u64,
    unlike: u64,
    differ_made: u64,
    differ_made_at_check: u64,
    differ_made_moved: u64,
    spent: [Spent; 6],
    most_gets: u64,
    most_commits: u64,
    lease: Lease,
}

/// `unanswered[i]` counts the calls with no error whose lease was lost in the walk, inside a provider call, or behind the last return, in that order.
#[derive(Default)]
struct Lease {
    lost: u64,
    answered: u64,
    other_error: u64,
    unanswered: [u64; 3],
    handed: u64,
    /// The calls of `unanswered[2]`, split: a Read gave content; no request was sent; requests were sent and no Read gave content.
    behind: [u64; 3],
    renewed: u64,
    renewed_differ: u64,
    behind_loss: bool,
    earlier: bool,
}

fn same(left: &Out, right: &Out) -> bool {
    left.verdict == right.verdict && left.record == right.record
}

impl Lease {
    fn weigh(&mut self, at: usize, out: &Out, twin: &Out, made: Option<&Out>) {
        self.behind_loss &= at > 0;
        let earlier = self.behind_loss;
        self.behind_loss |= twin.extra.lost > 0 || out.extra.lost > 0;
        let extra = &out.extra;
        if extra.lost == 0 {
            let differs = made.is_some_and(|made| !same(twin, made) && twin.extra.moved == 0);
            self.renewed += u64::from(extra.renewed > 0 && !earlier);
            self.renewed_differ += u64::from(extra.renewed > 0 && !earlier && differs);
            return;
        }
        self.lost += 1;
        self.answered += extra.answered;
        self.other_error += u64::from(extra.failed > 0 && extra.answered == 0);
        if extra.failed > 0 {
            return;
        }
        let place = match extra.lost_at {
            Some(Kind::Walk) => 0,
            Some(Kind::Close) => 2,
            _ => 1,
        };
        self.unanswered[place] += 1;
        let case = match (extra.content > 0, extra.requests == 0) {
            (true, _) => 0,
            (false, true) => 1,
            (false, false) => 2,
        };
        self.behind[case] += u64::from(place == 2);
        self.handed += u64::from(matches!(out.verdict, Verdict::Go(_)));
    }

    fn rows(&self) -> [(&'static str, u64); 12] {
        [
            (
                "steps in which a second worker took the lease or a host cancelled the task inside the call",
                self.lost,
            ),
            (
                "of those, calls that ended with LeaseLost or TaskCancelled",
                self.answered,
            ),
            (
                "of those, calls that ended with another error of the kernel",
                self.other_error,
            ),
            (
                "of those, calls that ended with no error, the loss laid in the walk",
                self.unanswered[0],
            ),
            (
                "of those, calls that ended with no error, the loss laid inside a provider call",
                self.unanswered[1],
            ),
            (
                "of those, calls that ended with no error, the loss laid behind the last return",
                self.unanswered[2],
            ),
            (
                "of the calls behind the last return, those in which a Read gave content",
                self.behind[0],
            ),
            (
                "of the calls behind the last return, those that sent no request",
                self.behind[1],
            ),
            (
                "of the calls behind the last return, those that sent requests and in which no Read gave content",
                self.behind[2],
            ),
            (
                "of the calls with no error, those that handed evidence on",
                self.handed,
            ),
            (
                "steps with a renewal inside the call, no loss in the call and none in an earlier step of the sequence",
                self.renewed,
            ),
            (
                "of those, steps that differ in process from the same step over the made gate and hold no move",
                self.renewed_differ,
            ),
        ]
    }
}

impl Kernel {
    pub fn behind_earlier_loss(&self) -> bool {
        self.lease.earlier
    }

    pub fn weigh(&mut self, at: usize, out: &Out, twin: &Out, made: Option<&Out>) {
        let extra = &out.extra;
        self.steps += 1;
        self.failed += extra.failed;
        self.unlike += u64::from(extra.unlike > 0);
        let earlier = self.lease.behind_loss && at > 0;
        self.lease.weigh(at, out, twin, made);
        self.lease.earlier = earlier;
        let (mut gets, mut commits) = (0, 0);
        for phase in COUNTED {
            let (sum, spent) = (&mut self.spent[phase as usize], extra.spent[phase as usize]);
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

    pub fn print(&self, lays_lease: bool) {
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
        let lease = self.lease.rows();
        for (name, steps) in lease.iter().filter(|_| lays_lease) {
            println!("lease\t{name}\t{steps}");
        }
        println!("cost\tphase\tgate reads\tgets\tpages\tcommits\tcommits refused\tsteps");
        let shown = match lays_lease {
            true => &COUNTED[..],
            false => &COUNTED[..4],
        };
        for phase in shown {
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
