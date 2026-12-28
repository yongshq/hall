use super::*;

/// Internal events for the client event loop.
pub(super) enum ClientLoopEvent {
    #[cfg(unix)]
    StdinInput(Vec<u8>),
    #[cfg(unix)]
    PixelMouse(Vec<u8>, crate::input::mouse::HostGeometry),
    #[cfg(unix)]
    DirectGraphicsResponse(direct_graphics::Response),
    #[cfg(windows)]
    StdinEvents(Vec<crate::protocol::ClientInputEvent>),
    Resize(u16, u16, u32, u32, bool),
    TerminalUnavailable(io::Error),
    ServerMessage {
        endpoint_id: endpoint::ClientEndpointId,
        generation: u64,
        message: Box<ServerMessage>,
    },
    ServerDisconnected {
        endpoint_id: endpoint::ClientEndpointId,
        generation: u64,
    },
    EndpointSupervisor(endpoint::EndpointSupervisorEvent),
    EndpointCatalog(Result<Vec<endpoint::SavedSshEndpoint>, String>),
    /// hall: a changed read of reeve's listing (plan step 3), from the reader of that generation.
    ReeveListing(u64, reeve_listing::ReeveListingRead),
    /// hall: the Changes view's scan of that generation, done off the UI thread, with the git
    /// files that tell when what it read changes, stamped before it ran.
    ChangesScanned(u64, Vec<changes::ChangeSet>, changes::GitWatch),
    /// hall: the Changes view's scan of that generation failed off the UI thread, and why.
    ChangesScanFailed(u64, String),
    /// hall: the Changes panel's look at the git files of its watch of that id, off the UI
    /// thread: whether one changed since it was stamped.
    ChangesLooked(u64, bool),
    /// hall: one file's diff for the Changes view, read off the UI thread.
    ChangesDiff {
        generation: u64,
        set_key: String,
        path: String,
        /// The file is one of an errand's copy's uncommitted edits.
        uncommitted: bool,
        diff: Box<changes::FileDiff>,
    },
    /// hall: the Changes panel's search of that generation, run off the UI thread.
    ChangesSearched {
        generation: u64,
        hits: Box<changes::SearchHits>,
        matched: usize,
    },
    /// hall: one set's files read for the Changes panel's search, off the UI thread.
    ChangesIndexed {
        generation: u64,
        set_key: String,
        files: Vec<changes::IndexedFile>,
    },
    ActivateEndpoint {
        endpoint_id: endpoint::ClientEndpointId,
        target: Option<shell::ClientEndpointFocusTarget>,
        /// A superseded handoff deliberately starts a fresh target-on epoch even when source and
        /// latest target have the same identity after restoration.
        force: bool,
    },
    Timer,
}
