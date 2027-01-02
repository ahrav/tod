use super::{
    CompartmentId, ConnectionId, ConnectorName, ConnectorVersion, ContentHash, CredentialRef,
    SchemaVersion, ScopeId, Timestamp,
};

#[derive(serde::Serialize, serde::Deserialize)]
/// Each `Connection` has its own admission state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConnectionState {
    Proposed,
    Admitted,
    Suspended,
    Revoked,
}

#[derive(serde::Serialize, serde::Deserialize)]
/// A serialized `Connection` identifies credentials solely by reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    pub id: ConnectionId,
    pub connector: ConnectorName,
    pub connector_version: ConnectorVersion,
    pub manifest: ContentHash,
    pub definition: Option<ContentHash>,
    pub credentials: Vec<CredentialRef>,
    pub state: ConnectionState,
    pub scope: ScopeId,
    pub compartment: CompartmentId,
    pub created_at: Timestamp,
    pub schema_version: SchemaVersion,
}

impl Connection {
    /// The connection starts in `ConnectionState::Proposed`, with `definition` set to `None` and `credentials`
    /// empty.
    #[must_use]
    pub fn new(
        id: ConnectionId,
        connector: ConnectorName,
        connector_version: ConnectorVersion,
        manifest: ContentHash,
        scope: ScopeId,
        compartment: CompartmentId,
        created_at: Timestamp,
    ) -> Self {
        Self {
            id,
            connector,
            connector_version,
            manifest,
            definition: None,
            credentials: Vec::new(),
            state: ConnectionState::Proposed,
            scope,
            compartment,
            created_at,
            schema_version: SchemaVersion::INITIAL,
        }
    }
}
