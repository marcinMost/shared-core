// shared-core - bitdrift's common client/server libraries
// Copyright Bitdrift, Inc. All rights reserved.

#[cfg(test)]
#[path = "./configuration_test.rs"]
mod configuration_test;

use crate::persistence::{BackendState, PersistedSessionState, StartedSessionRecord};
use crate::{DeferredCallback, Initialization, LoadedState, Mutation};
use bd_time::TimeProvider;
use std::sync::Arc;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

//
// Strategy
//

/// The canonical session policy used by the mobile SDKs.
pub struct Strategy {
  initial_session_id: Option<String>,
  inactivity_timeout: Option<Duration>,
  time_provider: Arc<dyn TimeProvider>,
}

impl Strategy {
  pub fn new(
    initial_session_id: Option<String>,
    inactivity_timeout: Option<Duration>,
    time_provider: Arc<dyn TimeProvider>,
  ) -> Self {
    Self {
      initial_session_id,
      inactivity_timeout,
      time_provider,
    }
  }

  pub(crate) const fn is_activity_based(&self) -> bool {
    self.inactivity_timeout.is_some()
  }

  pub(crate) fn initialize(
    &self,
    persisted: Option<PersistedSessionState>,
    pending_started_sessions: Vec<StartedSessionRecord>,
  ) -> Initialization {
    // A supplied initial ID always establishes a boundary; it does not create a lasting ownership
    // mode for later timer or explicit rotations.
    if let Some(session_id) = &self.initial_session_id {
      return self.new_session(
        session_id.clone(),
        persisted.map(|state| state.current_session_id),
        pending_started_sessions,
      );
    }

    if let (Some(timeout), Some(persisted)) = (self.inactivity_timeout, persisted) {
      let now = self.time_provider.now();
      let mut state = LoadedState {
        persisted: PersistedSessionState {
          previous_process_session_id: Some(persisted.current_session_id.clone()),
          ..persisted
        },
        pending_started_sessions,
        last_activity_write: Some(now),
      };
      let mutation = self.on_session_id_with_timeout(&mut state, timeout);
      return Initialization { state, mutation };
    }

    self.new_session(Self::generate_session_id(), None, pending_started_sessions)
  }

  pub(crate) fn on_session_id(&self, state: &mut LoadedState) -> Mutation {
    self
      .inactivity_timeout
      .map_or_else(Mutation::default, |timeout| {
        self.on_session_id_with_timeout(state, timeout)
      })
  }

  pub(crate) fn start_new_session(
    &self,
    session_id: Option<String>,
    state: Option<&LoadedState>,
    persisted: Option<PersistedSessionState>,
    pending_started_sessions: Vec<StartedSessionRecord>,
  ) -> Initialization {
    let previous_process_session_id = state.as_ref().map_or_else(
      || persisted.map(|state| state.current_session_id),
      |state| state.persisted.previous_process_session_id.clone(),
    );
    self.new_session(
      session_id.unwrap_or_else(Self::generate_session_id),
      previous_process_session_id,
      pending_started_sessions,
    )
  }

  fn on_session_id_with_timeout(&self, state: &mut LoadedState, timeout: Duration) -> Mutation {
    let now = self.time_provider.now();
    let BackendState::ActivityBased { last_activity } = &mut state.persisted.backend else {
      return Mutation::default();
    };
    let previous_last_activity = OffsetDateTime::from(*last_activity);
    *last_activity = now.into();

    if now < previous_last_activity || now - previous_last_activity > timeout {
      let session_id = Self::generate_session_id();
      state.persisted.current_session_id.clone_from(&session_id);
      state.persisted.current_session_start = now.into();
      state
        .pending_started_sessions
        .push(StartedSessionRecord::new(session_id.clone(), now));
      state.last_activity_write = Some(now);
      return Mutation {
        persist_state: true,
        persist_pending: true,
        callback: Some(DeferredCallback::SessionIdChanged(session_id)),
      };
    }

    Mutation {
      persist_state: true,
      ..Default::default()
    }
  }

  fn new_session(
    &self,
    session_id: String,
    previous_process_session_id: Option<String>,
    mut pending_started_sessions: Vec<StartedSessionRecord>,
  ) -> Initialization {
    let now = self.time_provider.now();
    pending_started_sessions.push(StartedSessionRecord::new(session_id.clone(), now));
    let backend =
      self
        .inactivity_timeout
        .map_or(BackendState::Fixed, |_| BackendState::ActivityBased {
          last_activity: now.into(),
        });

    Initialization {
      state: LoadedState {
        persisted: PersistedSessionState {
          current_session_id: session_id.clone(),
          current_session_start: now.into(),
          previous_process_session_id,
          backend,
        },
        pending_started_sessions,
        last_activity_write: Some(now),
      },
      mutation: Mutation {
        persist_state: true,
        persist_pending: true,
        callback: Some(DeferredCallback::SessionIdChanged(session_id)),
      },
    }
  }

  fn generate_session_id() -> String {
    Uuid::new_v4().to_string()
  }
}

pub trait Callbacks: Send + Sync {
  fn session_id_changed(&self, session_id: &str);
}
