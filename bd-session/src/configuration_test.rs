// shared-core - bitdrift's common client/server libraries
// Copyright Bitdrift, Inc. All rights reserved.

use super::Callbacks;
use crate::Strategy as SessionStrategy;
use bd_time::TestTimeProvider;
use pretty_assertions::assert_eq;
use std::sync::Arc;
use tempfile::TempDir;
use time::OffsetDateTime;

#[derive(Default)]
struct TestCallbacks(parking_lot::Mutex<Vec<String>>);

impl Callbacks for TestCallbacks {
  fn session_id_changed(&self, session_id: &str) {
    self.0.lock().push(session_id.to_string());
  }
}

#[tokio::test]
async fn seeded_and_explicit_sessions_notify_after_persistence() {
  let directory = TempDir::new().unwrap();
  let callbacks = Arc::new(TestCallbacks::default());
  let strategy = SessionStrategy::configuration(
    directory.path(),
    Some("initial".to_string()),
    None,
    callbacks.clone(),
    Arc::new(TestTimeProvider::new(OffsetDateTime::now_utc())),
  );

  assert_eq!("initial", strategy.session_id().await.unwrap());
  assert_eq!(vec!["initial"], *callbacks.0.lock());

  let prepared = strategy
    .prepare_start_new_session_with_id(Some("provided".to_string()))
    .unwrap();
  assert_eq!("provided", prepared.current_session_id());
  assert_eq!(vec!["initial"], *callbacks.0.lock());

  let callback = strategy.persist_prepared(prepared).await;
  strategy.run_prepared_callback(callback);
  assert_eq!(vec!["initial", "provided"], *callbacks.0.lock());
}
