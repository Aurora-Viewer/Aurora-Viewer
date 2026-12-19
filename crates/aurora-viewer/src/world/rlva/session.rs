//! Aurora uses generation tickets to invalidate stale environment loads.
//! The asset cache can outlive both the issuing attachment and the viewer session.
use super::{Command, Uuid};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ticket {
    session: u64,
    incarnation: u64,
    request: u64,
}

#[derive(Default)]
pub(crate) struct EnvironmentRequest {
    session: u64,
    incarnation: u64,
    request: u64,
    issuer: Option<Uuid>,
    pending: Option<Command>,
}

impl EnvironmentRequest {
    fn ticket(&self) -> Ticket {
        Ticket {
            session: self.session,
            incarnation: self.incarnation,
            request: self.request,
        }
    }

    pub(super) fn start(&mut self, issuer: Uuid, command: Command) {
        if self.issuer != Some(issuer) {
            self.incarnation = self.incarnation.wrapping_add(1);
        }
        self.request = self.request.wrapping_add(1);
        self.issuer = Some(issuer);
        self.pending = Some(command);
    }

    pub(super) fn current(&self) -> Option<Uuid> {
        self.pending.as_ref().and(self.issuer)
    }

    pub(crate) fn poll(&mut self) -> Option<(Ticket, Uuid, Command)> {
        Some((self.ticket(), self.issuer?, self.pending.take()?))
    }

    pub(crate) fn defer(&mut self, ticket: Ticket, issuer: Uuid, command: Command) {
        if self.ticket() == ticket && self.issuer == Some(issuer) && self.pending.is_none() {
            self.request = self.request.wrapping_add(1);
            self.pending = Some(command);
        }
    }

    pub(super) fn cancel(&mut self, issuer: Uuid) {
        if self.issuer == Some(issuer) {
            self.clear();
        }
    }

    pub(super) fn clear(&mut self) {
        self.pending = None;
        self.issuer = None;
        self.incarnation = self.incarnation.wrapping_add(1);
    }

    pub(super) fn reset(&mut self) {
        self.clear();
        self.session = self.session.wrapping_add(1);
    }
}

#[test]
fn rlva_environment_tickets_do_not_cross_detach_reuse_or_relogin() {
    let mut requests = EnvironmentRequest::default();
    let id = Uuid::from_u128(12);
    let cmd = Command::parse("setenv_preset:sky=force").unwrap();
    for reset in [false, true] {
        requests.start(id, cmd.clone());
        let (old, _, _) = requests.poll().unwrap();
        if reset {
            requests.reset();
        } else {
            requests.cancel(id);
        }
        requests.start(id, cmd.clone());
        let (new, _, _) = requests.poll().unwrap();
        requests.defer(old, id, cmd.clone());
        assert!(requests.poll().is_none());
        requests.defer(new, id, cmd.clone());
        let (next, _, _) = requests.poll().unwrap();
        requests.defer(new, id, cmd.clone());
        assert!(requests.poll().is_none());
        assert_ne!(new, next);
    }
}
