//! Each `Mutant` changes one adapter step to violate its associated `Rule`.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mutant {
    IndexKeepsOldEntries,
    IndexSetAtFirstPut,
}
