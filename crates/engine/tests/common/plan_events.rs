//! Plans one request with a fresh engine and returns the plan with the events it sent. A test that ignores the events
//! uses `plan_req.rs`.
use engine::api::*;
use engine::events::*;
use std::sync::Arc;

pub fn plan_events(req: BatchRequest) -> (Plan, Vec<EngineEvent>) {
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "t");
    let p = Engine::new()
        .unwrap()
        .plan(req, &rep, &CancelToken::default())
        .unwrap();
    (p, sink.take())
}
