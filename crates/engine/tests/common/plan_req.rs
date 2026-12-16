//! Plans one request with a fresh engine and returns the plan. A test that reads the events uses `plan_events.rs`.
use engine::api::*;
use engine::events::*;
use std::sync::Arc;

pub fn plan_req(req: BatchRequest) -> Plan {
    let rep = Reporter::new(Arc::new(NullSink), "t");
    Engine::new()
        .unwrap()
        .plan(req, &rep, &CancelToken::default())
        .unwrap()
}
