//! The three bounded proofs of the first formal enrollment, compiled only by the prover's build: invariant 3
//! over the wait's edges, invariant 2 over the operation id's encoding and the operation's edges from `Unknown`,
//! `Confirmed` and `Failed`, and invariant 6 over the fence comparison and the token's successor. Each harness
//! holds its ledger rows' fixed blocks word for word, each followed by its statement sheet's covers, and calls
//! pure functions of the core alone.

#[kani::proof]
fn kani_i3_wait_settles_once() {
    use crate::machines::{self, Refused};
    use crate::records::WaitState::{self, Cancelled, Completed, Open, TimedOut};
    let wait_state = |n: u8| -> WaitState {
        match n % 4 {
            0 => Open,
            1 => Completed,
            2 => TimedOut,
            _ => Cancelled,
        }
    };
    let from = wait_state(kani::any::<u8>());
    let to = wait_state(kani::any::<u8>());
    let got = machines::wait(from, to);
    let settled = |s: WaitState| matches!(s, Completed | TimedOut | Cancelled);
    if settled(from) {
        assert!(
            got == Err(Refused { from, to }),
            "i3: settled wait refuses every move"
        );
    } else {
        let expected = if settled(to) {
            Ok(to)
        } else {
            Err(Refused { from, to })
        };
        assert!(
            got == expected,
            "i3: open wait accepts exactly its three settlements"
        );
    }
    kani::cover!(
        from == Open && to == Completed && got == Ok(Completed),
        "i3: an open wait completes"
    );
    kani::cover!(
        from == Open && to == TimedOut && got == Ok(TimedOut),
        "i3: an open wait times out"
    );
    kani::cover!(
        from == Open && to == Cancelled && got == Ok(Cancelled),
        "i3: an open wait is cancelled"
    );
    kani::cover!(
        from == Completed && got.is_err(),
        "i3: a completed wait refuses a move"
    );
    kani::cover!(
        from == TimedOut && got.is_err(),
        "i3: a timed-out wait refuses a move"
    );
    kani::cover!(
        from == Cancelled && got.is_err(),
        "i3: a cancelled wait refuses a move"
    );
    kani::cover!(
        from == Open && to == Open && got.is_err(),
        "i3: an open wait refuses to stay open"
    );
}

#[kani::proof]
#[kani::unwind(75)]
fn kani_i2_operation_identity() {
    use crate::records::{
        CompartmentId, OperationId, ScopeId, Serves, SubjectId, TaskId, Timestamp,
    };
    let [ca, cb, ta, tb, sa, sb] = kani::any::<[u128; 6]>();
    let [fa, fb] = kani::any::<[bool; 2]>();
    let [ka, da, kb, db] = kani::any::<[[u8; 4]; 4]>();
    let [ak, ad, bk, bd] = kani::any::<[u8; 4]>();
    kani::assume(ak <= 4 && ad <= 4);
    kani::assume(bk <= 4 && bd <= 4);
    let at = |b: u128| Timestamp::from_millis((b >> 80) as u64);
    let scope = |b| CompartmentId::of(ScopeId::mint(at(b), b).unwrap());
    let task = |b| TaskId::mint(at(b), b).unwrap();
    let serves = |f: bool, b| {
        if f {
            Serves::Finding(SubjectId::mint(at(b), b).unwrap())
        } else {
            Serves::Goal
        }
    };
    let (k1, d1) = (&ka[..usize::from(ak)], &da[..usize::from(ad)]);
    let (k2, d2) = (&kb[..usize::from(bk)], &db[..usize::from(bd)]);
    let key_equal =
        ca == cb && fa == fb && (if fa { sa == sb } else { ta == tb }) && k1 == k2 && d1 == d2;
    let stream = |c: CompartmentId, t: TaskId, s: Serves, k: &[u8], d: &[u8]| {
        let mut out = [0u8; 74];
        let mut n = 0usize;
        OperationId::encode(c, t, s, k, d, |piece: &[u8]| {
            out[n..n + piece.len()].copy_from_slice(piece);
            n += piece.len();
        });
        (n, out)
    };
    let (na, a) = stream(scope(ca), task(ta), serves(fa, sa), k1, d1);
    let (nb, b) = stream(scope(cb), task(tb), serves(fb, sb), k2, d2);
    let encoded_equal = a[..na] == b[..nb];
    assert!(
        !key_equal || encoded_equal,
        "i2: equal action keys keep one encoding"
    );
    assert!(
        key_equal || !encoded_equal,
        "i2: distinct action keys have distinct encodings"
    );
    kani::cover!(
        fa && fb && ta != tb && key_equal && encoded_equal,
        "i2: two tasks that serve one finding share one encoding"
    );
    kani::cover!(
        !fa && !fb && ca == cb && ta != tb && k1 == k2 && d1 == d2 && !encoded_equal,
        "i2: two goal tasks of one scope keep distinct encodings"
    );
    kani::cover!(
        ca == cb
            && !fa
            && !fb
            && ta == tb
            && k1 == b"ab"
            && d1 == b"c"
            && k2 == b"a"
            && d2 == b"bc"
            && !encoded_equal,
        "i2: a moved field boundary changes the encoding"
    );
    kani::cover!(
        !fa && fb && ca == cb && ta == sb && k1 == k2 && d1 == d2 && !encoded_equal,
        "i2: a goal tag and a finding tag over equal id bits stay apart"
    );
    kani::cover!(
        ak == 4 && ad == 4 && bk == 4 && bd == 4,
        "i2: all four texts reach the bound"
    );
    kani::cover!(
        ak == 0 || ad == 0 || bk == 0 || bd == 0,
        "i2: a text is empty"
    );
    use crate::records::OperationState::{Confirmed, Dispatched, Failed, Intended, Unknown};
    let op_from = match kani::any::<u8>() % 3 {
        0 => Unknown,
        1 => Confirmed,
        _ => Failed,
    };
    let op_to = match kani::any::<u8>() % 5 {
        0 => Intended,
        1 => Dispatched,
        2 => Confirmed,
        3 => Failed,
        _ => Unknown,
    };
    let edge = crate::machines::operation(op_from, op_to);
    let allowed = op_from == Unknown && matches!(op_to, Confirmed | Failed);
    let want = if allowed {
        Ok(op_to)
    } else {
        Err(crate::machines::Refused {
            from: op_from,
            to: op_to,
        })
    };
    assert!(
        edge == want,
        "i2: unknown settles only to confirmed or failed and both are final"
    );
    kani::cover!(
        op_from == Unknown && op_to == Confirmed && edge == Ok(Confirmed),
        "i2: an unknown outcome settles to confirmed"
    );
    kani::cover!(
        op_from == Unknown && op_to == Dispatched && edge.is_err(),
        "i2: an unknown outcome refuses dispatch"
    );
}

#[kani::proof]
fn kani_i6_fencing() {
    use crate::records::FencingToken;
    let x: u64 = kani::any();
    let y: u64 = kani::any();
    let present: bool = kani::any();
    let after_grant: bool = kani::any();
    let offered = FencingToken::new(x).unwrap();
    let other = FencingToken::new(y).unwrap();
    let next = offered.successor();
    let expect_next = if x == u64::MAX { None } else { Some(x + 1) };
    assert!(
        next.map(FencingToken::get) == expect_next,
        "i6: successor is the next value or none at maximum"
    );
    if after_grant && x != u64::MAX {
        assert!(
            !offered.passes(next),
            "i6: earlier token fails after one grant"
        );
    } else {
        let stored = present.then_some(other);
        assert!(
            offered.passes(stored) == (present && x == y),
            "i6: fence requires present equal token"
        );
    }
    kani::cover!(
        !after_grant && present && x < y,
        "i6: a token below the stored one is judged"
    );
    kani::cover!(
        !after_grant && present && x == y,
        "i6: a token equal to the stored one is judged"
    );
    kani::cover!(
        !after_grant && present && x > y,
        "i6: a token above the stored one is judged"
    );
    kani::cover!(
        !after_grant && !present && x == u64::MAX,
        "i6: the largest token meets an absent task"
    );
    kani::cover!(!after_grant && x == 0, "i6: the initial token is judged");
    kani::cover!(
        after_grant && x != u64::MAX && next.is_some(),
        "i6: a grant raises the token and the earlier one is presented"
    );
}
