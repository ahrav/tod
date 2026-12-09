//! The supporting types that the records name in their fields. Each keeps its inner value private and is built
//! through a constructor that checks it, so a rule on a field lives in the field's type.

mod hash;

pub use hash::ContentHash;
