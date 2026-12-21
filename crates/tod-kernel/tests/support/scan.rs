use tod_core::ports::record_store::{Record, Transaction, Versioned};
use tod_core::records::{CompartmentId, ContentHash, Key, encode};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Put(usize),
    Commit(usize),
    Row(Key),
}

pub type Hit = (Place, usize);

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn terms(token: &[u8], content: &[u8], puts: &[(CompartmentId, Vec<u8>)]) -> Vec<Vec<u8>> {
    let blobs = puts.iter().filter(|(_, bytes)| holds(bytes, token));
    let blobs = blobs.map(|(_, bytes)| ContentHash::of(bytes));
    let mut terms = vec![token.to_vec()];
    for hash in std::iter::once(ContentHash::of(content)).chain(blobs) {
        terms.push(hash.as_bytes().to_vec());
        terms.push(hex(hash.as_bytes()).into_bytes());
    }
    terms
}

pub fn holds(hay: &[u8], term: &[u8]) -> bool {
    hay.windows(term.len()).any(|window| window == term)
}

fn find(hits: &mut Vec<Hit>, terms: &[Vec<u8>], place: &Place, hay: &[u8]) {
    for (at, term) in terms.iter().enumerate() {
        if holds(hay, term) && !hits.contains(&(place.clone(), at)) {
            hits.push((place.clone(), at));
        }
    }
}

fn find_in(hits: &mut Vec<Hit>, terms: &[Vec<u8>], place: &Place, record: &Record) {
    let stored = encode(record).expect("a stored record encodes");
    find(hits, terms, place, &stored);
    find(hits, terms, place, format!("{record:?}").as_bytes());
}

pub fn scan(
    terms: &[Vec<u8>],
    puts: &[(CompartmentId, Vec<u8>)],
    applied: &[Transaction],
    rows: &[Versioned],
) -> Vec<Hit> {
    for term in terms {
        let planted = [b"before ".as_slice(), term, b" after"].concat();
        assert!(holds(&planted, term), "the matcher finds a planted term");
    }
    let mut hits = Vec::new();
    for (at, (_, bytes)) in puts.iter().enumerate() {
        find(&mut hits, terms, &Place::Put(at), bytes);
    }
    for (at, commit) in applied.iter().enumerate() {
        for put in commit.puts() {
            find_in(&mut hits, terms, &Place::Commit(at), put.record());
        }
    }
    for row in rows {
        find_in(
            &mut hits,
            terms,
            &Place::Row(row.record().key()),
            row.record(),
        );
    }
    hits
}

#[track_caller]
pub fn assert_none(hits: &[Hit]) {
    let rule = "no byte of a restricted read stands in a store";
    assert!(hits.is_empty(), "{rule}: {hits:?}");
}
