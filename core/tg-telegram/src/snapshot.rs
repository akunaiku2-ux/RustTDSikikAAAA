//! Plaintext session snapshot and its bridge to the grammers session types.
//!
//! Why a separate plaintext type: the SQLite row stores a *sealed* frame
//! ([`crate::seal`]), while tests and migrations need to reason about the
//! structure. Keeping the two apart means "what is stored" and "what is
//! understood" can be verified independently.
//!
//! The plaintext snapshot is versioned JSON. Unknown fields are ignored
//! (forward compatible reads), but a **newer version** is refused rather than
//! guessed: a session that we half-understand would be worse than none.
//!
//! Types are re-used from `grammers-session` (feature `serde`) instead of
//! being re-declared: a hand-copied mirror would drift silently, and drift in
//! an auth key or update state is a data-loss bug.

use grammers_session::types::{
    ChannelState, DcOption, PeerAuth, PeerId, PeerInfo, UpdateState, UpdatesState,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tg_core_types::{CoreError, CoreResult};

/// Version of the plaintext snapshot format.
pub const SNAPSHOT_VERSION: u32 = 1;
/// Hard cap: a snapshot beyond this is treated as corrupt, not loaded.
pub const MAX_PEERS: usize = 100_000;

/// Everything `grammers_session::Session` keeps, minus nothing that matters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub v: u32,
    pub home_dc: i32,
    pub dc_options: HashMap<i32, DcOption>,
    pub peers: HashMap<PeerId, PeerInfo>,
    pub updates_state: UpdatesState,
}

impl SessionSnapshot {
    /// Snapshot equivalent to `grammers_session::SessionData::default()`
    /// (statically known DC options, empty peers, zero update state).
    pub fn from_default_session_data() -> Self {
        let data = grammers_session::SessionData::default();
        let mut peers = HashMap::new();
        for peer in data.peer_infos.values() {
            peers.insert(peer.id(), peer.clone());
        }
        Self {
            v: SNAPSHOT_VERSION,
            home_dc: data.home_dc,
            dc_options: data.dc_options,
            peers,
            updates_state: data.updates_state,
        }
    }

    /// Convert into `grammers_session::SessionData` for `import_to`.
    pub fn to_session_data(&self) -> grammers_session::SessionData {
        grammers_session::SessionData {
            home_dc: self.home_dc,
            dc_options: self.dc_options.clone(),
            peer_infos: self.peers.clone(),
            updates_state: self.updates_state.clone(),
        }
    }

    /// Number of statically known DC options a fresh session carries.
    pub fn known_dc_count(&self) -> usize {
        self.dc_options.len()
    }

    /// Serialize to JSON bytes.
    pub fn to_bytes(&self) -> CoreResult<Vec<u8>> {
        Ok(serde_json::to_vec(self)?)
    }

    /// Parse and validate JSON bytes.
    pub fn from_bytes(bytes: &[u8]) -> CoreResult<Self> {
        let snapshot: Self = serde_json::from_slice(bytes)?;
        snapshot.validate()?;
        Ok(snapshot)
    }

    /// Structural checks. Cheap, no crypto, no I/O.
    pub fn validate(&self) -> CoreResult<()> {
        if self.v != SNAPSHOT_VERSION {
            return Err(CoreError::InvalidArgument(format!(
                "session snapshot version {} is not supported (this build reads v{SNAPSHOT_VERSION})",
                self.v
            )));
        }
        if self.home_dc <= 0 {
            return Err(CoreError::InvalidArgument(format!(
                "home datacenter {} is not a valid DC id",
                self.home_dc
            )));
        }
        if self.peers.len() > MAX_PEERS {
            return Err(CoreError::InvalidArgument(format!(
                "session snapshot has {} peers (max {MAX_PEERS})",
                self.peers.len()
            )));
        }
        for (key, info) in &self.peers {
            if *key != info.id() {
                return Err(CoreError::InvalidArgument(
                    "session snapshot has a peer keyed under the wrong id".into(),
                ));
            }
        }
        Ok(())
    }

    /// Apply one update-state advance, mirroring grammers' own semantics.
    pub fn apply_update_state(&mut self, update: &UpdateState) {
        match update {
            UpdateState::All(state) => {
                self.updates_state = state.clone();
            }
            UpdateState::Primary { pts, date, seq } => {
                self.updates_state.pts = *pts;
                self.updates_state.date = *date;
                self.updates_state.seq = *seq;
            }
            UpdateState::Secondary { qts } => {
                self.updates_state.qts = *qts;
            }
            UpdateState::Channel { id, pts } => {
                if let Some(existing) = self.updates_state.channels.iter_mut().find(|c| c.id == *id)
                {
                    existing.pts = *pts;
                } else {
                    self.updates_state.channels.push(ChannelState {
                        id: *id,
                        pts: *pts,
                    });
                }
            }
        }
    }

    /// Merge peer info using grammers' own "or-assign" rule.
    pub fn cache_peer(&mut self, info: PeerInfo) {
        match self.peers.get_mut(&info.id()) {
            Some(existing) => {
                existing.extend_info(&info);
            }
            None => {
                self.peers.insert(info.id(), info);
            }
        }
    }

    /// Look up cached authority for a peer.
    pub fn peer_auth(&self, peer: PeerId) -> Option<PeerAuth> {
        self.peers.get(&peer).and_then(PeerInfo::auth)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use grammers_session::types::ChannelKind;

    fn sample() -> SessionSnapshot {
        SessionSnapshot::from_default_session_data()
    }

    #[test]
    fn default_snapshot_has_known_dcs() {
        let s = sample();
        // Telegram publishes five primary DCs; grammers knows them statically.
        assert_eq!(s.known_dc_count(), 5);
        assert!(s.dc_options.contains_key(&2));
        s.validate().expect("default snapshot is valid");
    }

    #[test]
    fn json_round_trip_preserves_everything() {
        let mut s = sample();
        s.home_dc = 4;
        s.cache_peer(PeerInfo::Channel {
            id: 1234567,
            auth: Some(PeerAuth::from_hash(-42)),
            kind: Some(ChannelKind::Megagroup),
        });
        let bytes = s.to_bytes().unwrap();
        let back = SessionSnapshot::from_bytes(&bytes).unwrap();
        assert_eq!(s, back);
        assert_eq!(back.home_dc, 4);
        assert_eq!(
            back.peer_auth(PeerId::channel_unchecked(1234567)),
            Some(PeerAuth::from_hash(-42))
        );
    }

    #[test]
    fn auth_key_survives_the_round_trip() {
        let mut s = sample();
        let mut dc = s.dc_options.get(&2).cloned().expect("dc 2");
        dc.auth_key = Some([0x5a; 256]);
        s.dc_options.insert(2, dc);
        let back = SessionSnapshot::from_bytes(&s.to_bytes().unwrap()).unwrap();
        assert_eq!(back.dc_options[&2].auth_key, Some([0x5a; 256]));
    }

    #[test]
    fn newer_version_is_refused_not_guessed() {
        let mut s = sample();
        s.v = SNAPSHOT_VERSION + 1;
        let err = SessionSnapshot::from_bytes(&s.to_bytes().unwrap()).unwrap_err();
        assert!(err.to_string().contains("not supported"));
    }

    #[test]
    fn invalid_home_dc_is_rejected() {
        let mut s = sample();
        s.home_dc = 0;
        assert!(s.validate().is_err());
        s.home_dc = -3;
        assert!(s.validate().is_err());
    }

    #[test]
    fn peer_keyed_under_wrong_id_is_rejected() {
        let mut s = sample();
        let info = PeerInfo::Chat { id: 77 };
        s.peers.insert(PeerId::chat_unchecked(78), info);
        assert!(s.validate().is_err());
    }

    #[test]
    fn corrupt_json_is_an_error_not_a_panic() {
        assert!(SessionSnapshot::from_bytes(b"{not json").is_err());
        assert!(SessionSnapshot::from_bytes(b"").is_err());
        assert!(SessionSnapshot::from_bytes(b"[]").is_err());
    }

    #[test]
    fn caching_a_peer_twice_merges_instead_of_duplicating() {
        let mut s = sample();
        s.cache_peer(PeerInfo::User {
            id: 9,
            auth: None,
            bot: Some(true),
            is_self: None,
        });
        s.cache_peer(PeerInfo::User {
            id: 9,
            auth: Some(PeerAuth::from_hash(5)),
            bot: None,
            is_self: Some(false),
        });
        assert_eq!(s.peers.len(), 1);
        let info = &s.peers[&PeerId::user_unchecked(9)];
        assert_eq!(info.auth(), Some(PeerAuth::from_hash(5)));
        match info {
            PeerInfo::User { bot, is_self, .. } => {
                assert_eq!(*bot, Some(true), "earlier bot flag must be kept");
                assert_eq!(*is_self, Some(false));
            }
            other => panic!("unexpected peer info: {other:?}"),
        }
    }

    #[test]
    fn update_state_variants_are_applied() {
        let mut s = sample();
        s.apply_update_state(&UpdateState::Primary {
            pts: 100,
            date: 11,
            seq: 3,
        });
        assert_eq!(s.updates_state.pts, 100);
        assert_eq!(s.updates_state.qts, 0);
        s.apply_update_state(&UpdateState::Secondary { qts: 7 });
        assert_eq!(s.updates_state.qts, 7);
        s.apply_update_state(&UpdateState::Channel { id: 55, pts: 1 });
        s.apply_update_state(&UpdateState::Channel { id: 55, pts: 9 });
        assert_eq!(s.updates_state.channels.len(), 1);
        assert_eq!(s.updates_state.channels[0].pts, 9);
        let all = UpdatesState {
            pts: 1,
            qts: 2,
            date: 3,
            seq: 4,
            channels: vec![],
        };
        s.apply_update_state(&UpdateState::All(all));
        assert_eq!(s.updates_state.pts, 1);
        assert!(s.updates_state.channels.is_empty());
    }

    #[test]
    fn session_data_bridge_is_lossless_for_what_we_store() {
        let mut s = sample();
        s.home_dc = 5;
        let data = s.to_session_data();
        assert_eq!(data.home_dc, 5);
        assert_eq!(data.dc_options.len(), s.dc_options.len());
        assert_eq!(data.updates_state, s.updates_state);
    }
}
