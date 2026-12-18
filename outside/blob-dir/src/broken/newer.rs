//! These mutants violate the `put_batch` or `get_within` contract.

use std::collections::BTreeSet;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::{BlobStore, BoundedBlob};
use tod_core::records::{CompartmentId, ContentHash};

use super::{Broken, Mutant};
use crate::{DirBlobStore, blob_name, compartment_name};

fn refused(detail: &str) -> PortError {
    PortError::new(PortErrorKind::Refused, detail)
}

impl Broken {
    fn measured(
        &self,
        dir: &str,
        name: &str,
        hash: &ContentHash,
        bound: u64,
    ) -> Result<BoundedBlob, PortError> {
        let Some((file, len)) = self.inner.measure(dir, name)? else {
            return Ok(BoundedBlob::Absent);
        };
        if len > bound {
            return Ok(BoundedBlob::Longer(len));
        }
        let bytes = DirBlobStore::read_measured(file, len)?;
        DirBlobStore::check(&bytes, hash)?;
        Ok(BoundedBlob::Within(bytes))
    }

    pub(super) fn within(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
        bound: u64,
    ) -> Result<BoundedBlob, PortError> {
        use BoundedBlob as B;
        use Mutant as M;
        let inner = &self.inner;
        let (dir, name) = (compartment_name(compartment), blob_name(hash));
        let key = (dir.clone(), name.clone());
        let right = |bound: u64| self.measured(&dir, &name, hash, bound);
        Ok(match self.mutant {
            M::WithinMissingIsEmpty => match right(bound)? {
                B::Absent => B::Within(Vec::new()),
                answer => answer,
            },
            M::WithinMissingIsLongerZero => match right(bound)? {
                B::Absent => B::Longer(0),
                answer => answer,
            },
            M::WithinAbsentAfterMiss => {
                if self.state().missed.contains(&key) {
                    return Ok(B::Absent);
                }
                let answer = right(bound)?;
                if answer == B::Absent {
                    self.state().missed.insert(key);
                }
                answer
            }
            M::WithinAbsentOverBound => match right(bound)? {
                B::Longer(_) => B::Absent,
                answer => answer,
            },
            M::WithinMissesBatchedBlobs if !self.state().listed.contains(&key) => B::Absent,
            M::WithinKeyIsFirstByte => {
                let mut entries = self.entries(&dir).into_iter();
                let Some(first) = entries.find(|entry| entry.starts_with(&name[..2])) else {
                    return Ok(B::Absent);
                };
                match inner.measure(&dir, &first)? {
                    None => B::Absent,
                    Some((_, len)) if len > bound => B::Longer(len),
                    Some((file, len)) => B::Within(DirBlobStore::read_measured(file, len)?),
                }
            }
            M::WithinIgnoresCompartment => {
                for other in std::iter::once(dir.clone()).chain(self.entries("")) {
                    let answer = self.measured(&other, &name, hash, bound)?;
                    if answer != B::Absent {
                        return Ok(answer);
                    }
                }
                B::Absent
            }
            M::LongerLeaksAcrossCompartments => {
                let own = right(bound)?;
                if own != B::Absent {
                    return Ok(own);
                }
                for other in self.entries("") {
                    if let B::Longer(len) = self.measured(&other, &name, hash, bound)? {
                        return Ok(B::Longer(len));
                    }
                }
                B::Absent
            }
            M::WithinStrictlyBelowBound => match right(bound)? {
                B::Within(bytes) if bytes.len() as u64 == bound => B::Longer(bound),
                answer => answer,
            },
            M::WithinUpToBoundPlusOne => right(bound.saturating_add(1))?,
            M::WithinCutsToBound => match right(bound)? {
                B::Longer(_) => {
                    let mut bytes = inner.read(&dir, &name)?.unwrap_or_default();
                    bytes.truncate(usize::try_from(bound).unwrap_or(usize::MAX));
                    B::Within(bytes)
                }
                answer => answer,
            },
            M::WithinFirst4096 => match right(bound)? {
                B::Within(mut bytes) => {
                    bytes.truncate(4_096);
                    B::Within(bytes)
                }
                answer => answer,
            },
            M::WithinBoundWrapsAt32Bits => right(bound & 0xffff_ffff)?,
            M::WithinBoundAsSigned if i64::try_from(bound).is_err() => {
                match inner.measure(&dir, &name)? {
                    None => B::Absent,
                    Some((_, len)) => B::Longer(len),
                }
            }
            M::WithinConsumes => {
                let answer = right(bound)?;
                if matches!(answer, B::Within(_)) {
                    self.remove(&dir, &name);
                }
                answer
            }
            M::LongerAnswersBound => match right(bound)? {
                B::Longer(_) => B::Longer(bound),
                answer => answer,
            },
            M::LongerAnswersBoundPlusOne => match right(bound)? {
                B::Longer(_) => B::Longer(bound.saturating_add(1)),
                answer => answer,
            },
            M::LongerAnswersExcess => match right(bound)? {
                B::Longer(len) => B::Longer(len - bound),
                answer => answer,
            },
            M::LongerCountsCharacters => match right(bound)? {
                B::Longer(_) => {
                    let bytes = inner.read(&dir, &name)?.unwrap_or_default();
                    B::Longer(String::from_utf8_lossy(&bytes).chars().count() as u64)
                }
                answer => answer,
            },
            M::LongerWrapsAt16Bits => match right(bound)? {
                B::Longer(len) => B::Longer(len & 0xffff),
                answer => answer,
            },
            M::LongerRemoves => {
                let answer = right(bound)?;
                if matches!(answer, B::Longer(_)) {
                    self.remove(&dir, &name);
                }
                answer
            }
            M::ZeroBoundIsAbsent if bound == 0 => B::Absent,
            M::ZeroBoundIsUnbounded if bound == 0 => right(u64::MAX)?,
            M::EmptyBlobAbsentAboveZero => match right(bound)? {
                B::Within(bytes) if bytes.is_empty() && bound > 0 => B::Absent,
                answer => answer,
            },
            M::WithinKeepsDefaultBody => match inner.get(compartment, hash)? {
                None => B::Absent,
                Some(bytes) if bytes.len() as u64 > bound => B::Longer(bytes.len() as u64),
                Some(bytes) => B::Within(bytes),
            },
            M::GetAbsentAfterLonger => {
                let answer = right(bound)?;
                let mut state = self.state();
                if matches!(answer, B::Longer(_)) {
                    state.longer.insert(key);
                } else {
                    state.longer.remove(&key);
                }
                answer
            }
            _ => right(bound)?,
        })
    }

    pub(super) fn batch(
        &self,
        compartment: CompartmentId,
        payloads: &[&[u8]],
    ) -> Result<Vec<ContentHash>, PortError> {
        use Mutant as M;
        let inner = &self.inner;
        let mut dir = compartment_name(compartment);
        let hashes: Vec<ContentHash> = payloads
            .iter()
            .map(|bytes| ContentHash::of(bytes))
            .collect();
        let keys: Vec<ContentHash> = match self.mutant {
            M::BatchHashCoversCompartment => payloads
                .iter()
                .map(|bytes| {
                    ContentHash::of(&[&compartment.scope().to_bytes()[..], bytes].concat())
                })
                .collect(),
            M::BatchHashCoversFirst64KiB => payloads
                .iter()
                .map(|bytes| ContentHash::of(&bytes[..bytes.len().min(65_536)]))
                .collect(),
            _ => hashes.clone(),
        };
        let names: Vec<String> = keys.iter().map(blob_name).collect();
        let holds = |dir: &str, index: usize| {
            let found = inner.read(dir, &names[index])?;
            Ok::<bool, PortError>(found.as_deref() == Some(payloads[index]))
        };
        let repeats = |index: usize| names[..index].contains(&names[index]);
        let last = payloads.len().saturating_sub(1);

        match self.mutant {
            M::EmptyBatchRefused if payloads.is_empty() => {
                return Err(refused("the batch is empty"));
            }
            M::EmptyBatchStoresEmptyBlob if payloads.is_empty() => {
                inner.put(compartment, b"")?;
                return Ok(Vec::new());
            }
            M::EmptyBatchReturnsOneHash if payloads.is_empty() => {
                return Ok(vec![ContentHash::of(b"")]);
            }
            M::BatchStoresNothing => return Ok(hashes),
            M::BatchRefusesEqualPayloads if (0..payloads.len()).any(repeats) => {
                return Err(refused("the batch holds two equal payloads"));
            }
            M::BatchOfStoredPayloadsRefused if !payloads.is_empty() => {
                let mut all = true;
                for index in 0..payloads.len() {
                    all &= holds(&dir, index)?;
                }
                if all {
                    return Err(refused("the compartment holds every payload"));
                }
            }
            M::BatchSkipsWhenFirstStands if !payloads.is_empty() && holds(&dir, 0)? => {
                return Ok(hashes);
            }
            M::BatchSkipsWhenLastStands if !payloads.is_empty() && holds(&dir, last)? => {
                return Ok(hashes);
            }
            M::BatchShowsAtNextBatch => {
                let now = (0..payloads.len())
                    .map(|index| (dir.clone(), names[index].clone(), payloads[index].to_vec()))
                    .collect();
                let waiting = std::mem::replace(&mut self.state().waiting_batch, now);
                for (dir, name, bytes) in waiting {
                    inner.write(&dir, &name, &bytes)?;
                }
                return Ok(hashes);
            }
            M::BatchIntoFirstCompartment => {
                dir = self.state().first_batch.get_or_insert(dir).clone();
            }
            _ => {}
        }
        if payloads.is_empty() {
            return Ok(Vec::new());
        }

        let mut kept: Vec<usize> = (0..payloads.len()).collect();
        match self.mutant {
            M::BatchStoresFirstAlone => kept.truncate(1),
            M::BatchSkipsLast if kept.len() > 1 => kept.truncate(last),
            M::BatchStoresUpTo16 => kept.truncate(16),
            M::BatchSkipsEmptyAmongOthers if kept.len() > 1 => {
                kept.retain(|index| !payloads[*index].is_empty());
            }
            M::BatchSkipsPayloadHeldElsewhere => {
                let mut new = Vec::new();
                for index in kept {
                    let mut elsewhere = false;
                    for other in self.entries("") {
                        elsewhere |= other != dir && holds(&other, index)?;
                    }
                    if !elsewhere {
                        new.push(index);
                    }
                }
                kept = new;
            }
            _ => {}
        }
        let mut targets = vec![dir.clone()];
        if self.mutant == M::BatchLeaksToOthers {
            targets.extend(self.entries("").into_iter().filter(|other| *other != dir));
        }

        let mut written = Vec::new();
        for target in &targets {
            for &index in &kept {
                let bytes = match self.mutant {
                    M::BatchCutsAt4096 => &payloads[index][..payloads[index].len().min(4_096)],
                    _ => payloads[index],
                };
                if inner.read(target, &names[index])?.as_deref() != Some(bytes) {
                    inner.place(target, &names[index], bytes)?;
                    if *target == dir {
                        written.push(index);
                    }
                } else if repeats(index) {
                    match self.mutant {
                        M::BatchEqualPayloadRemoves => self.remove(target, &names[index]),
                        M::BatchKeepsSecondCopy => {
                            inner.place(target, &format!("{}.copy", names[index]), bytes)?;
                        }
                        _ => {}
                    }
                }
            }
            let path = inner.root().join(target);
            if path.is_dir() {
                inner.settle(&path)?;
            }
        }

        match self.mutant {
            M::ThirdBatchRemoves => {
                let mut state = self.state();
                for name in names.iter().collect::<BTreeSet<_>>() {
                    let count = state
                        .batches
                        .entry((dir.clone(), name.clone()))
                        .or_default();
                    *count += 1;
                    if *count == 3 {
                        self.remove(&dir, name);
                    }
                }
            }
            M::BatchClearsCompartment => {
                for entry in self.entries(&dir) {
                    if !names.contains(&entry) {
                        self.remove(&dir, &entry);
                    }
                }
            }
            _ => {}
        }

        Ok(match self.mutant {
            M::BatchHashesSorted => {
                let mut sorted = keys;
                sorted.sort();
                sorted
            }
            M::BatchHashesDistinct => {
                let mut seen = BTreeSet::new();
                keys.into_iter().filter(|key| seen.insert(*key)).collect()
            }
            M::BatchHashesReversed => keys.into_iter().rev().collect(),
            M::BatchHashesOfWrittenPayloads => {
                written.into_iter().map(|index| keys[index]).collect()
            }
            M::BatchOrdersByIndexText => {
                let mut order: Vec<usize> = (0..keys.len()).collect();
                order.sort_by_key(ToString::to_string);
                order.into_iter().map(|index| keys[index]).collect()
            }
            _ => keys,
        })
    }
}
