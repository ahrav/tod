use std::cell::RefCell;
use std::collections::BTreeSet;

thread_local! {
    static USED: RefCell<BTreeSet<&'static str>> = const { RefCell::new(BTreeSet::new()) };
}

pub(crate) fn mark(name: &'static str) {
    USED.with_borrow_mut(|used| used.insert(name));
}

pub fn take() -> BTreeSet<&'static str> {
    USED.take()
}

pub(crate) fn keeping<T>(name: &'static str, act: impl FnOnce() -> T) -> T {
    let had = USED.with_borrow(|used| used.contains(name));
    let out = act();
    if !had {
        USED.with_borrow_mut(|used| used.remove(name));
    }
    out
}

pub const CANCEL: &str = "the caller cancels";
pub const SECOND_BIND: &str = "a second Bind";
pub const SECOND_PRINCIPAL: &str = "a second principal";
pub const OWN_UNSEEN: &str = "an own record that the principal may not see";
pub const HIDDEN: &str = "a record hidden from the principal";
pub const NARROW_GRANT: &str = "a grant narrower than asked";
pub const REFUSED: &str = "a Bind refused";

pub const INPUTS: [&str; 7] = [
    CANCEL,
    SECOND_BIND,
    SECOND_PRINCIPAL,
    OWN_UNSEEN,
    HIDDEN,
    NARROW_GRANT,
    REFUSED,
];

pub const WRITE: &str = "a write between two requests";
pub const REMOVAL: &str = "a removal between two requests";
pub const HIDE: &str = "a record hidden between two requests";
