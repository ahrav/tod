//! `Content` holds the bytes of one connector read, and its debug text shows their count alone.

use std::fmt;
use std::sync::Arc;

use crate::ports::connector::{Answer, Connector, Cover, Read, Revision, Window};
use crate::records::{Locator, Timestamp};

/// `Content` holds the bytes of one connector read. `Debug` formats the byte count as `Content(N bytes)`.
///
/// Rust permits reads of `Content.0` only within the defining module and its descendants. Rust reports E0616 for a
/// read elsewhere:
///
/// ```compile_fail,E0616
/// use tod_core::retention::Content;
///
/// let content = Content::new(b"token".to_vec());
/// let bytes = &content.0;
/// ```
///
/// `Content::len` exposes the byte count to callers outside the defining module:
///
/// ```
/// use tod_core::retention::Content;
///
/// let content = Content::new(b"token".to_vec());
/// let length: usize = content.len();
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct Content(Vec<u8>);

impl Content {
    #[must_use]
    pub const fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Content {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Content({} bytes)", self.0.len())
    }
}

/// At registration, the host declares the most it may retain from each connector answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retention {
    Durable,
    ReferenceOnly,
    Transient,
}

/// When [`HeldAnswer::bytes`] withholds content, `Withheld::asked` records the caller's requested use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    Keep,
    Turn,
}

/// [`HeldAnswer::bytes`] returns `Some(Err(Withheld { declaration, asked }))` when the answer has content and
/// `declaration` is `ReferenceOnly` or `Transient`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Withheld {
    pub declaration: Retention,
    pub asked: Use,
}

/// Every answer from `Registered::read` carries the registration's `Retention`.
///
/// Rust reports E0616 when code outside the defining module and its descendants writes to `Registered::retention`:
///
/// ```compile_fail,E0616
/// # use std::sync::Arc;
/// # use tod_core::ports::connector::InMemoryConnector;
/// # use tod_core::records::ConnectorName;
/// # use tod_core::retention::{Registered, Retention};
/// # let connector = Arc::new(InMemoryConnector::new(ConnectorName::new("scripted").unwrap()));
/// let mut registered = Registered::new(connector, Retention::Transient);
/// registered.retention = Retention::Durable;
/// ```
///
/// Rust reports E0616 when code outside the defining module and its descendants reads `Registered::connector`:
///
/// ```compile_fail,E0616
/// # use std::sync::Arc;
/// # use tod_core::ports::connector::InMemoryConnector;
/// # use tod_core::records::ConnectorName;
/// # use tod_core::retention::{Registered, Retention};
/// # let connector = Arc::new(InMemoryConnector::new(ConnectorName::new("scripted").unwrap()));
/// let mut registered = Registered::new(connector, Retention::Transient);
/// let adapter = &registered.connector;
/// ```
///
/// Code outside the defining module and its descendants reads the declaration through `Registered::retention`:
///
/// ```
/// # use std::sync::Arc;
/// # use tod_core::ports::connector::InMemoryConnector;
/// # use tod_core::records::ConnectorName;
/// # use tod_core::retention::{Registered, Retention};
/// # let connector = Arc::new(InMemoryConnector::new(ConnectorName::new("scripted").unwrap()));
/// let mut registered = Registered::new(connector, Retention::Transient);
/// let retention = registered.retention();
/// ```
pub struct Registered {
    connector: Arc<dyn Connector>,
    retention: Retention,
}

impl Registered {
    #[must_use]
    pub fn new(connector: Arc<dyn Connector>, retention: Retention) -> Self {
        Self {
            connector,
            retention,
        }
    }

    #[must_use]
    pub const fn retention(&self) -> Retention {
        self.retention
    }

    #[must_use]
    pub fn read(&self, read: &Read) -> HeldAnswer {
        let answer = self.connector.read(read);
        HeldAnswer {
            answer,
            retention: self.retention,
        }
    }
}

impl fmt::Debug for Registered {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Registered")
            .field("connector", &format_args!("dyn Connector"))
            .field("retention", &self.retention)
            .finish()
    }
}

/// [`Registered::read`] returns a `HeldAnswer`. Rust permits `HeldAnswer` struct literals only within the defining
/// module and its descendants, and a literal elsewhere fails at compile time with E0451:
///
/// ```compile_fail,E0451
/// # use std::sync::Arc;
/// # use tod_core::ports::connector::{Connector, InMemoryConnector, Read};
/// # use tod_core::records::{ConnectorName, Locator};
/// # use tod_core::retention::{HeldAnswer, Registered, Retention};
/// # let connector = Arc::new(InMemoryConnector::new(ConnectorName::new("scripted").unwrap()));
/// # let read = Read { resource: Locator::new("res").unwrap(), window: None };
/// # let answer = connector.read(&read);
/// let held = HeldAnswer { answer, retention: Retention::Transient };
/// ```
///
/// `Registered::new` with `Registered::read` builds a `HeldAnswer` outside the defining module:
///
/// ```
/// # use std::sync::Arc;
/// # use tod_core::ports::connector::{Connector, InMemoryConnector, Read};
/// # use tod_core::records::{ConnectorName, Locator};
/// # use tod_core::retention::{HeldAnswer, Registered, Retention};
/// # let connector = Arc::new(InMemoryConnector::new(ConnectorName::new("scripted").unwrap()));
/// # let read = Read { resource: Locator::new("res").unwrap(), window: None };
/// # let answer = connector.read(&read);
/// let held = Registered::new(connector, Retention::Transient).read(&read);
/// ```
///
/// Rust reports E0616 when code outside the defining module and its descendants writes to `HeldAnswer::retention`:
///
/// ```compile_fail,E0616
/// # use std::sync::Arc;
/// # use tod_core::ports::connector::{InMemoryConnector, Read};
/// # use tod_core::records::{ConnectorName, Locator};
/// # use tod_core::retention::{Registered, Retention};
/// # let connector = Arc::new(InMemoryConnector::new(ConnectorName::new("scripted").unwrap()));
/// # let read = Read { resource: Locator::new("res").unwrap(), window: None };
/// let mut held = Registered::new(connector, Retention::Transient).read(&read);
/// held.retention = Retention::Durable;
/// ```
///
/// Rust reports E0616 when code outside the defining module and its descendants reads `HeldAnswer::answer`:
///
/// ```compile_fail,E0616
/// # use std::sync::Arc;
/// # use tod_core::ports::connector::{InMemoryConnector, Read};
/// # use tod_core::records::{ConnectorName, Locator};
/// # use tod_core::retention::{Registered, Retention};
/// # let connector = Arc::new(InMemoryConnector::new(ConnectorName::new("scripted").unwrap()));
/// # let read = Read { resource: Locator::new("res").unwrap(), window: None };
/// let mut held = Registered::new(connector, Retention::Transient).read(&read);
/// let answer = &held.answer;
/// ```
///
/// Code outside the defining module and its descendants reads the answer's cover through `HeldAnswer::cover`:
///
/// ```
/// # use std::sync::Arc;
/// # use tod_core::ports::connector::{InMemoryConnector, Read};
/// # use tod_core::records::{ConnectorName, Locator};
/// # use tod_core::retention::{Registered, Retention};
/// # let connector = Arc::new(InMemoryConnector::new(ConnectorName::new("scripted").unwrap()));
/// # let read = Read { resource: Locator::new("res").unwrap(), window: None };
/// let mut held = Registered::new(connector, Retention::Transient).read(&read);
/// let cover = held.cover();
/// ```
pub struct HeldAnswer {
    answer: Answer,
    retention: Retention,
}

impl HeldAnswer {
    #[must_use]
    pub const fn reference(&self) -> &Locator {
        self.answer.reference()
    }

    #[must_use]
    pub const fn observed(&self) -> Timestamp {
        self.answer.observed()
    }

    #[must_use]
    pub const fn cover(&self) -> Cover {
        self.answer.cover()
    }

    #[must_use]
    pub const fn window(&self) -> Option<Window> {
        self.answer.window()
    }

    #[must_use]
    pub const fn revision(&self) -> Option<&Revision> {
        self.answer.revision()
    }

    #[must_use]
    pub fn length(&self) -> Option<usize> {
        self.answer.content().map(Content::len)
    }

    #[must_use]
    pub fn bytes(&self, asked: Use) -> Option<Result<&[u8], Withheld>> {
        let content = self.answer.content()?;
        match self.retention {
            Retention::Durable => Some(Ok(&content.0)),
            declaration @ (Retention::ReferenceOnly | Retention::Transient) => {
                Some(Err(Withheld { declaration, asked }))
            }
        }
    }
}

impl fmt::Debug for HeldAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HeldAnswer")
            .field("answer", &self.answer)
            .field("retention", &self.retention)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{Content, Registered, Retention, Use, Withheld};
    use crate::ports::connector::Window;
    use crate::ports::connector::{Cover, Fault, Freshness, InMemoryConnector, Read};
    use crate::records::{ConnectorName, Locator, Timestamp};

    #[test]
    fn the_one_function_hands_bytes_under_durable_alone() {
        let resource = Locator::new("res/one").unwrap();
        let connector = Arc::new(InMemoryConnector::new(
            ConnectorName::new("scripted").unwrap(),
        ));
        connector.hold(
            resource.clone(),
            Timestamp::from_millis(5),
            b"left tok-7".to_vec(),
        );
        connector.hold(
            resource.clone(),
            Timestamp::from_millis(6),
            b" more".to_vec(),
        );
        let read = Read {
            resource,
            window: None,
        };
        let covers = [
            (
                None,
                Cover::Whole(Freshness::Unstated),
                &b"left tok-7 more"[..],
            ),
            (
                Some(Fault::InPart),
                Cover::Part(Freshness::Unstated),
                b"left tok-7 more",
            ),
            (
                Some(Fault::Lag),
                Cover::Whole(Freshness::Behind),
                b"left tok-7",
            ),
        ];
        for (fault, cover, bytes) in covers {
            if let Some(fault) = fault {
                connector.fail(fault);
            }
            for declaration in [
                Retention::Durable,
                Retention::ReferenceOnly,
                Retention::Transient,
            ] {
                let held = Registered::new(connector.clone(), declaration).read(&read);
                let seen = (held.cover(), held.length());
                assert_eq!(
                    seen,
                    (cover, Some(bytes.len())),
                    "{declaration:?} under {fault:?}"
                );
                for asked in [Use::Keep, Use::Turn] {
                    let want = match declaration {
                        Retention::Durable => Ok(bytes),
                        Retention::ReferenceOnly | Retention::Transient => {
                            Err(Withheld { declaration, asked })
                        }
                    };
                    assert_eq!(
                        held.bytes(asked),
                        Some(want),
                        "{declaration:?} for {asked:?} under {fault:?}"
                    );
                    let text = format!("{:?}", held.bytes(asked));
                    let named = declaration == Retention::Durable
                        || text.contains(&format!("{declaration:?}"));
                    assert!(named, "the text of {text} names {declaration:?}");
                }
            }
        }
        let ends = [
            (Fault::Denied, Cover::Denied),
            (Fault::Down, Cover::Unavailable),
        ];
        for (fault, cover) in ends {
            connector.fail(fault);
            for declaration in [
                Retention::Durable,
                Retention::ReferenceOnly,
                Retention::Transient,
            ] {
                let held = Registered::new(connector.clone(), declaration).read(&read);
                for asked in [Use::Keep, Use::Turn] {
                    assert_eq!(
                        (held.cover(), held.bytes(asked), held.length()),
                        (cover, None, None),
                        "{declaration:?} for {asked:?} under {fault:?}: no bytes, no Withheld and no length"
                    );
                }
            }
        }
    }

    #[test]
    fn a_held_answer_hands_on_the_window_and_the_revision_of_its_answer() {
        let connector = Arc::new(InMemoryConnector::new(
            ConnectorName::new("scripted").unwrap(),
        ));
        connector.fail(Fault::InPart);
        let span = |to| Window::new(Timestamp::from_millis(4), Timestamp::from_millis(to));
        let read = Read {
            resource: Locator::new("res/one").unwrap(),
            window: Some(span(8).unwrap()),
        };
        let held = Registered::new(connector, Retention::Transient).read(&read);
        assert_eq!(held.window(), Some(span(6).unwrap()));
        let revision = held.revision().map(|revision| revision.as_str());
        assert_eq!(revision, Some("scripted@0"));
    }

    #[test]
    fn a_registration_and_a_held_answer_print_their_declaration_and_no_content() {
        let resource = Locator::new("res/one").unwrap();
        let connector = Arc::new(InMemoryConnector::new(
            ConnectorName::new("scripted").unwrap(),
        ));
        let at = Timestamp::from_millis(5);
        connector.hold(resource.clone(), at, b"canary-41".to_vec());
        let read = Read {
            resource,
            window: None,
        };
        for (declaration, name) in [
            (Retention::Durable, "Durable"),
            (Retention::Transient, "Transient"),
        ] {
            let registered = Registered::new(connector.clone(), declaration);
            assert_eq!(
                format!("{registered:?}"),
                format!("Registered {{ connector: dyn Connector, retention: {name} }}")
            );
            let held = registered.read(&read);
            let (text, answer) = (format!("{held:?}"), &held.answer);
            assert_eq!(
                text,
                format!("HeldAnswer {{ answer: {answer:?}, retention: {name} }}")
            );
            assert!(text.contains("Content(9 bytes)"), "{text}");
            for form in ["canary", "63616e617279", "99, 97, 110"] {
                assert!(!text.contains(form), "{form}: {text}");
            }
        }
    }

    #[test]
    fn a_content_prints_its_length_alone() {
        let token = b"canary-41";
        let content = Content::new([b"left ".as_slice(), token].concat());
        let text = format!("{content:?}");
        let hex: String = token.iter().map(|byte| format!("{byte:02x}")).collect();
        let decimal: Vec<String> = token.iter().map(u8::to_string).collect();
        assert_eq!(text, "Content(14 bytes)");
        assert!(
            !text.contains("canary"),
            "the text holds no byte of the token"
        );
        assert!(!text.contains(&hex), "the text holds no hex of the token");
        assert!(
            !text.contains(&decimal.join(", ")),
            "the text holds no decimal of the token's bytes"
        );
        let other = Content::new(vec![0; 14]);
        assert_eq!(
            format!("{other:?}"),
            text,
            "equal lengths print equal texts"
        );
        assert_ne!(other, content, "equality compares the bytes");
        assert_eq!((content.len(), content.is_empty()), (14, false));
        assert!(Content::new(Vec::new()).is_empty());
    }
}
