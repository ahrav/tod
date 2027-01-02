//! The execution workspace and the principal of a task, derived from the task's scope chain.
//!
//! An execution workspace is a root scope with every scope whose parent chain ends at it. A root scope is a
//! stored, well-formed [`Scope`] whose `parent` is `None` and whose id differs from [`ScopeId::STORE`]. A
//! task's execution workspace is the workspace of its own `scope`, and its principal is the agent of that
//! scope, named by the scope's id. An [`Identity`] is the pair of the two.
//!
//! [`Identity::of_chain`] derives an identity from the `id`, `scope` and `parent` fields of a resolved scope
//! chain. Host code sets a scope's `parent` at creation and preserves the value it reads on each later commit.

use crate::records::{Scope, ScopeId};

/// The execution workspace of a task, named by the id of the root scope that the task's scope chain ends at.
/// [`Identity::of_chain`] constructs a `WorkspaceId` from the root of a resolved scope chain.
///
/// Parsing 32 hex digits as a `WorkspaceId` fails at compile time with E0277:
///
/// ```compile_fail,E0277
/// use tod_core::identity::WorkspaceId;
/// # use tod_core::records::ScopeId;
///
/// let id: Option<WorkspaceId> = "0123456789abcdef0123456789abcdef".parse().ok();
/// ```
///
/// [`ScopeId`] parses the same text:
///
/// ```
/// # use tod_core::identity::WorkspaceId;
/// use tod_core::records::ScopeId;
///
/// let id: Option<ScopeId> = "0123456789abcdef0123456789abcdef".parse().ok();
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorkspaceId(ScopeId);

/// The principal of a task, the agent of the task's own scope, named by that scope's id.
/// [`Identity::of_chain`] constructs a `PrincipalId` from the first scope of a resolved scope chain.
///
/// Parsing 32 hex digits as a `PrincipalId` fails at compile time with E0277:
///
/// ```compile_fail,E0277
/// use tod_core::identity::PrincipalId;
/// # use tod_core::records::ScopeId;
///
/// let id: Option<PrincipalId> = "0123456789abcdef0123456789abcdef".parse().ok();
/// ```
///
/// [`ScopeId`] parses the same text:
///
/// ```
/// # use tod_core::identity::PrincipalId;
/// use tod_core::records::ScopeId;
///
/// let id: Option<ScopeId> = "0123456789abcdef0123456789abcdef".parse().ok();
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PrincipalId(ScopeId);

/// The pair that [`Identity::of_chain`] builds from a resolved scope chain: the root's id as the workspace and
/// the first scope's id as the principal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Identity {
    workspace: WorkspaceId,
    principal: PrincipalId,
}

impl WorkspaceId {
    /// The id of the root scope.
    #[must_use]
    pub const fn scope(self) -> ScopeId {
        self.0
    }
}

impl PrincipalId {
    /// The id of the task's own scope.
    #[must_use]
    pub const fn scope(self) -> ScopeId {
        self.0
    }
}

impl Identity {
    /// The identity of `chain`, the task's own scope first and the root last, or `None` where the chain is
    /// empty, its last scope has a parent, a scope's `parent` differs from the id of the scope after it, a scope
    /// fails [`Scope::is_well_formed`], or a scope has id [`ScopeId::STORE`]. The workspace is the last scope's
    /// id and the principal the first scope's id.
    #[must_use]
    pub fn of_chain<'a>(chain: impl IntoIterator<Item = &'a Scope>) -> Option<Self> {
        let admissible = |scope: &Scope| scope.is_well_formed() && scope.id != ScopeId::STORE;
        let mut chain = chain.into_iter();
        let first = chain.next().filter(|scope| admissible(scope))?;
        let mut last = first;
        for next in chain {
            if last.parent != Some(next.id) || !admissible(next) {
                return None;
            }
            last = next;
        }
        last.parent.is_none().then_some(Self {
            workspace: WorkspaceId(last.id),
            principal: PrincipalId(first.id),
        })
    }

    /// The id of the chain's root, as the workspace.
    #[must_use]
    pub const fn workspace(self) -> WorkspaceId {
        self.workspace
    }

    /// The id of the chain's first scope, as the principal.
    #[must_use]
    pub const fn principal(self) -> PrincipalId {
        self.principal
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Debug;
    use std::hash::Hash;

    use super::{Identity, PrincipalId, WorkspaceId};
    use crate::records::{
        Alias, AliasSet, Authority, Budget, CompartmentId, Cost, GoalVersion, Purpose, Scope,
        ScopeId, ScopeName, ScopeState, Timestamp,
    };

    const AT: Timestamp = Timestamp::from_millis(1);

    fn scope(draw: u128, parent: Option<&Scope>) -> Scope {
        let id = ScopeId::mint(AT, draw).unwrap();
        let budget = Budget::capped_at(Cost::from_billionths(1));
        let mut scope = Scope::new(id, Authority::empty(), budget, CompartmentId::of(id), AT);
        scope.parent = parent.map(|parent| parent.id);
        scope
    }

    fn tree() -> [Scope; 3] {
        let r = scope(1, None);
        let c = scope(2, Some(&r));
        let g = scope(3, Some(&c));
        [r, c, g]
    }

    fn pair<'a>(chain: impl IntoIterator<Item = &'a Scope>) -> Option<(ScopeId, ScopeId)> {
        let identity = Identity::of_chain(chain)?;
        Some((identity.workspace().scope(), identity.principal().scope()))
    }

    fn derives<T: Debug + Clone + Copy + PartialEq + Eq + PartialOrd + Ord + Hash>() {}

    #[test]
    fn a_chain_names_its_root_and_its_first_scope() {
        let [r, c, g] = tree();
        assert_eq!(pair([&r]), Some((r.id, r.id)), "ID-1 row 1");
        let alone = Identity::of_chain([&r]).unwrap();
        let bytes = |identity: Identity| identity.workspace().scope().to_bytes();
        assert_eq!(bytes(alone), alone.principal().scope().to_bytes());
        assert_eq!(pair([&c, &r]), Some((r.id, c.id)), "ID-1 row 2");
        assert_eq!(pair([&g, &c, &r]), Some((r.id, g.id)), "ID-1 row 3");
        let mut changed = [g.clone(), c.clone(), r.clone()];
        for scope in &mut changed {
            scope.name = ScopeName::new("renamed").unwrap();
            scope.aliases = AliasSet::new([Alias::new("elsewhere").unwrap()]).unwrap();
            scope.purpose = Some(Purpose::new("another purpose").unwrap());
            scope.state = ScopeState::Archived;
            scope.authority = Authority::empty().with_read(CompartmentId::of(scope.id));
            scope.budget = Budget::capped_at(Cost::from_billionths(9));
            scope.goal_version = GoalVersion::new(7).unwrap();
            scope.paused_at = Some(Timestamp::from_millis(5));
            scope.compartment = CompartmentId::of(ScopeId::STORE);
            scope.created_at = Timestamp::from_millis(9);
        }
        let handed = changed.clone();
        assert_eq!(pair(&changed), Some((r.id, g.id)), "ID-1 row 4");
        assert_eq!(changed, handed);
        derives::<WorkspaceId>();
        derives::<PrincipalId>();
        derives::<Identity>();
        let identity = Identity::of_chain([&c, &r]).unwrap();
        assert_eq!(bytes(identity), r.id.to_bytes());
        assert_eq!(identity.principal().scope().to_bytes(), c.id.to_bytes());
        assert_eq!(Identity::of_chain([&c, &r]), Some(identity));
        assert_ne!(Identity::of_chain([&g, &c, &r]), Some(identity));
    }

    #[test]
    fn a_chain_that_breaks_one_rule_names_nothing() {
        let [r, c, g] = tree();
        let store = Scope::store(AT);
        let (mut first, mut root) = (c.clone(), r.clone());
        (first.scope, root.scope) = (r.id, c.id);
        let under_store = scope(4, Some(&store));
        let lone = scope(5, None);
        let chains: [(&str, Vec<&Scope>); 8] = [
            ("an empty chain", vec![]),
            ("a last scope with a parent", vec![&c]),
            ("a broken link", vec![&g, &r]),
            ("a root before the last scope", vec![&lone, &r]),
            ("an ill-formed first scope", vec![&first, &r]),
            ("an ill-formed root", vec![&c, &root]),
            ("the store's scope", vec![&store]),
            ("the store's scope as a parent", vec![&under_store, &store]),
        ];
        for (rule, chain) in chains {
            assert_eq!(Identity::of_chain(chain), None, "{rule}");
        }
    }
}
