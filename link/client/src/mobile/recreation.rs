//! In-process configuration changes can tear down NativeActivity. Only move
//! unsent drafts. Never carry a live transport, permissions, actions, approvals,
//! texture handles, input widgets or an old transcript into a new window.
use super::*;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;

struct Drafts {
    text: VecDeque<(DraftKey, String)>,
    files: capture::Capture,
}

impl Drafts {
    fn park(link: &mut Link) -> Self {
        let files = link.capture.park_files(link.destination.as_ref());
        if let Some(key) = link.destination.take() {
            let text = std::mem::take(&mut link.inputs[5]);
            link.cache_draft(key, text);
        }
        Self {
            text: std::mem::take(&mut link.drafts),
            files,
        }
    }

    fn install(self, link: &mut Link) {
        link.drafts = self.text;
        link.capture = self.files;
    }
}

// Restarting Core within the Activity observes the same ownership rules as
// display rotation. Do not replay an old command, approval or upload.
pub(super) fn restart_local(link: &mut Link) -> OnDevice {
    let drafts = Drafts::park(link);
    let (state, mut fresh) = OnDevice::start();
    drafts.install(&mut fresh);
    *link = fresh;
    state
}

pub struct RetainedDrafts {
    session: [u8; 32],
    remote: Drafts,
    target: String,
    pin: String,
    local: Option<(Drafts, device::BlankDrafts)>,
}

fn session_key(link: &Link) -> [u8; 32] {
    Sha256::digest(txt(&link.session["token"])).into()
}

impl RetainedDrafts {
    /// Called only when the Activity is handing off to its own replacement.
    pub fn take(visible: &mut Link, local: Option<&mut (Link, OnDevice)>) -> Self {
        let (remote, local) = match local {
            Some((remote, state)) => {
                let blanks = state.park_blanks(visible);
                (remote, Some((Drafts::park(visible), blanks)))
            }
            None => (visible, None),
        };
        // A pre-commit upload can be parked. A message already in transit
        // must not reappear as a second sendable draft.
        remote.cancel_upload();
        if let Some((key, sent)) = &remote.send_pending {
            if remote.destination.as_ref() == Some(key) && remote.inputs[5] == *sent {
                remote.inputs[5].clear();
            }
            remote.drafts.retain(|(k, value)| k != key || value != sent);
        }
        Self {
            session: session_key(remote),
            remote: Drafts::park(remote),
            target: std::mem::take(&mut remote.target),
            pin: std::mem::take(&mut remote.pin),
            local,
        }
    }

    /// No actions are replayed. A fresh subscription revalidates the device
    /// and conversation before its draft can be shown, changed or sent.
    pub fn restore(self, ctx: &Context, link: &mut Link) -> Option<(Link, OnDevice)> {
        if session_key(link) != self.session {
            return None;
        }
        if link.logged_in() {
            self.remote.install(link);
            if !self.target.is_empty() {
                link.target = self.target;
                link.pin = self.pin;
                link.sync_wait = Some(remote_sync::Wait::default());
                link.refresh(ctx);
            }
        }
        self.local.map(|(drafts, blanks)| {
            let (mut state, mut active) = OnDevice::start();
            drafts.install(&mut active);
            state.restore_blanks(blanks);
            (std::mem::replace(link, active), state)
        })
    }
}
