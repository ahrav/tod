//! Each `Mutant` changes one adapter step. Its `Rule` identifies the requirement it violates or classifies the
//! change as `Unstated` or `Legal`.

/// `Rule` classifies adapter changes against the rustdoc for `Intake`, `Batch` and `Position` in `tod-core` and
/// the port's entries under `docs/decisions/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rule {
    Order,
    Max,
    Start,
    Consumes,
    AtLeastOne,
    Reached,
    Rising,
    Ack,
    Sources,
    Refused,
    Whole,
    Keeps,
    Failed,
    Door,
    /// The documents leave the point open, and the variant takes a side other than the adapter's.
    Unstated,
    /// The documents allow the variant.
    Legal,
}

impl Rule {
    pub const ALL: [Self; 16] = [
        Self::Order,
        Self::Max,
        Self::Start,
        Self::Consumes,
        Self::AtLeastOne,
        Self::Reached,
        Self::Rising,
        Self::Ack,
        Self::Sources,
        Self::Refused,
        Self::Whole,
        Self::Keeps,
        Self::Failed,
        Self::Door,
        Self::Unstated,
        Self::Legal,
    ];

    /// The words of the document that states the rule.
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::Order => "`read` returns up to `max` deliveries of `source` [...] in push order",
            Self::Max => "`read` returns up to `max` deliveries",
            Self::Start => {
                "after the greater of `after` and the acknowledged position; later reads of `source` return only deliveries beyond its acknowledged position"
            }
            Self::Consumes => "and consumes nothing, so a repeated read returns the same batch",
            Self::AtLeastOne => {
                "it holds at least one when `max` is above zero and a delivery stands past that start, so only an empty batch shows the source drained"
            }
            Self::Reached => {
                "`position` is the last arrival's position, or the position the read started after when it returned none"
            }
            Self::Rising => {
                "each source's sequence of deliveries, numbered in push order; the source's adapter numbers its deliveries upward"
            }
            Self::Ack => {
                "`ack` advances the acknowledged position of `source` to `through` when `through` exceeds it; it is idempotent and moves the acknowledged position only forward"
            }
            Self::Sources => {
                "each source's sequence of deliveries; the name of an intake source is opaque text of 1 to 256 bytes, compared byte for byte"
            }
            Self::Refused => {
                "`Refused` means `after` lies past every position the source has reached, and the read changed nothing"
            }
            Self::Whole => {
                "an `Arrival` carries the source's delivery key, a kind, subjects, the raw payload bytes and, where the source knows them, a correlation id and a task"
            }
            Self::Keeps => {
                "the source keeps every delivery until it is acknowledged, so a crash between the read and the commit loses nothing; a source needs no worker to keep its deliveries"
            }
            Self::Failed => "a failed read that changes nothing",
            Self::Door => "an adapter refuses at its own door what the kernel refuses",
            Self::Unstated => "no sentence of the port's documents",
            Self::Legal => "allowed by the port's documents",
        }
    }
}

macro_rules! mutants {
    ($($name:ident: $rule:ident, $text:literal;)+) => {
        /// One variant of the adapter.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum Mutant {
            $($name,)+
        }

        impl Mutant {
            pub const ALL: &[Self] = &[$(Self::$name,)+];

            #[must_use]
            pub const fn rule(self) -> Rule {
                match self {
                    $(Self::$name => Rule::$rule,)+
                }
            }

            /// The step the variant runs.
            #[must_use]
            pub const fn text(self) -> &'static str {
                match self {
                    $(Self::$name => $text,)+
                }
            }

            #[must_use]
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$name => stringify!($name),)+
                }
            }
        }
    };
}

mutants! {
    OrderByKey: Order, "a push takes its place among the source's deliveries by its key";
    NewestFirst: Order, "a push goes ahead of the source's unacknowledged deliveries";
    SwapsInLongBatch: Order, "a batch of seven or more arrivals holds its last two exchanged";
    OneMoreThanMax: Max, "a read returns up to one delivery more than `max`";
    IgnoresMax: Max, "a read returns every delivery past its start";
    NoneIsOne: Max, "a read of none returns one delivery";
    MaxAboveSixIsUnbounded: Max, "a read with `max` above six returns every delivery past its start";
    IgnoresAck: Start, "a read starts after `after` alone";
    IgnoresAfter: Start, "a read starts after the acknowledged position alone";
    StartsAtAfter: Start, "a read after a position above the acknowledgement returns the delivery at it";
    StartsAfterLesser: Start, "a read starts after the lesser of `after` and the acknowledged position";
    SkipsOne: Start, "a read leaves out the first delivery past its start";
    ReadAcks: Consumes, "a read acknowledges through the position it reached";
    ReadDropsFirst: Consumes, "a read removes the first delivery it returned";
    SecondReadMovesOn: Consumes, "a read that repeats the one before it starts where that one ended";
    FullReadAcks: Consumes, "a read that returns the source's last delivery acknowledges through it";
    EmptyReadAcks: Consumes, "an empty read acknowledges through its `after`";
    EverySecondReadEmpty: AtLeastOne, "every second read of a handle returns no delivery";
    HoldsBackTheLast: AtLeastOne, "a read never returns the source's last delivery";
    EmptyBelowAck: AtLeastOne, "a read below the acknowledged position returns no delivery";
    EmptyAtMaxOne: AtLeastOne, "a read of one returns no delivery";
    SkipsEveryEighth: AtLeastOne, "no read returns a source's eighth, sixteenth or further such delivery";
    MaxKeptIn32Bits: AtLeastOne, "a read keeps the low 32 bits of `max`, so a `max` of 2^32 reads none";
    EmptyReadAtStart: Reached, "an empty read reaches the start position";
    EmptyReadAtAck: Reached, "an empty read reaches the acknowledged position";
    EmptyReadAtAfter: Reached, "an empty read reaches its `after`, also below the acknowledged position";
    EmptyReadAtLast: Reached, "an empty read reaches the source's last delivery";
    ReachesOnePast: Reached, "a batch names each delivery one position above its own";
    ReachesSourceLast: Reached, "a batch ends at the source's last position";
    RenumbersAfterAck: Rising, "an acknowledgement removes the deliveries it covers and numbers the others from the first position";
    RestartsWhenDrained: Rising, "a push into a source whose every delivery is acknowledged takes the first position again";
    RenumbersAtOpen: Rising, "an open removes the acknowledged deliveries and numbers the others from the first position";
    AckKeepsNothing: Ack, "`ack` keeps nothing";
    AckMovesBack: Ack, "`ack` sets the acknowledged position to `through`, also below it";
    AckOneLess: Ack, "`ack` advances to the position below `through`";
    AckOneMore: Ack, "`ack` advances to the position above `through`";
    RepeatedAckAdvances: Ack, "an `ack` at the acknowledged position advances it by one";
    FirstAckOnly: Ack, "a source keeps its first `ack` alone";
    AckIgnoresTheLast: Ack, "an `ack` through the source's last delivery keeps nothing";
    AckAtStartResets: Ack, "an `ack` through the start position sets the acknowledged position to the start";
    OthersAcksUnseen: Ack, "a handle applies the acknowledgements of other handles at its open alone";
    OneLogForAll: Sources, "every source reads and acknowledges one log";
    AckReachesAll: Sources, "an `ack` advances every source";
    SourceCutAt16: Sources, "a source is told by the first 16 bytes of its name";
    SourceFoldsCase: Sources, "a source is told by its name with ASCII letters in lower case";
    PayloadOfSameKey: Sources, "a delivery reads back with the payload last pushed under its key in any source";
    RefusesAtLast: Refused, "a read after the source's last position is refused";
    RefusedAsUnavailable: Refused, "a read past every position answers `Unavailable`";
    RefusedReadAcks: Refused, "a refused read acknowledges through its `after`";
    RefusesBelowAck: Refused, "a read below the acknowledged position is refused";
    DropsSubjects: Whole, "a delivery reads back with no subject";
    DropsCorrelation: Whole, "a delivery reads back with no correlation id";
    DropsTask: Whole, "a delivery reads back with no task";
    PayloadCutAtNul: Whole, "a payload ends ahead of its first zero byte";
    PayloadLossyUtf8: Whole, "a payload reads back as text, each byte outside UTF-8 replaced";
    PayloadCrlfToLf: Whole, "a payload reads back with each CR LF as LF";
    PayloadTrimmed: Whole, "a payload reads back without its trailing white space";
    PayloadLengthInOneByte: Whole, "a payload of 256 bytes or more reads back as its length modulo 256 first bytes";
    EmptyPayloadReadsAsZero: Whole, "an empty payload reads back as one zero byte";
    SubjectsAsSet: Whole, "the subjects read back in rising order, each once";
    SubjectsReversed: Whole, "the subjects read back in reverse";
    KeepsTwoSubjects: Whole, "a delivery reads back with its first two subjects alone";
    KindOfFirst: Whole, "a delivery reads back with the kind of its source's first delivery";
    KeyOfFirst: Whole, "a delivery reads back with the key of its source's first delivery";
    CorrelationNeedsTask: Whole, "a correlation id is kept beside a task alone";
    TaskNeedsCorrelation: Whole, "a task is kept beside a correlation id alone";
    SwapsCorrelationAndTask: Whole, "the correlation id and the task read back exchanged";
    LongKeyCut: Whole, "a key of more than 64 bytes reads back as its first 64";
    KeepsInMemoryOnly: Keeps, "a push stays in its handle and reaches no file";
    AcksInMemoryOnly: Keeps, "an `ack` stays in its handle and reaches no file";
    NoCatchUp: Keeps, "a handle reads the file at its open alone";
    FailedReadAcks: Failed, "a failed read acknowledges through its `after`";
    FailedReadDropsFirst: Failed, "a failed read removes the first unacknowledged delivery";
    DoorTakesAnyPayload: Door, "a push takes a payload of any length";
    DoorTakesAnySubjects: Door, "a push takes any number of subjects";
    NeverRefuses: Unstated, "a read past every position is empty at its `after`";
    RefusesUnknownSource: Unstated, "a read of a source with no push and no `ack` is refused";
    DropsRepeatOfPendingKey: Unstated, "a push under the key of an unacknowledged delivery adds none";
    RepeatReplacesPending: Unstated, "a push under the key of an unacknowledged delivery takes that delivery's place";
    AckPastLastRefused: Unstated, "an `ack` past the source's last delivery is refused";
    AckPastLastClamped: Unstated, "an `ack` past the source's last delivery advances to that delivery";
    PageOfOne: Legal, "a read returns at most one delivery";
    PageOfTwo: Legal, "a read returns at most two deliveries";
    CountsAcrossSources: Legal, "one count numbers the deliveries of every source, so a source's positions have gaps";
}
