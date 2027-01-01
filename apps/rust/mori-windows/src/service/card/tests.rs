use super::*;
use std::sync::{mpsc, Condvar, Mutex};

fn state(id: &str, generation: i64) -> Value {
    json!({"enabled":true,"context":{"deviceId":id,"generation":generation},"revision":11})
}
struct Fixture {
    _shared: Arc<Shared>,
    core: Core,
    pipe: mpsc::Receiver<WriteRequest>,
}
impl Fixture {
    fn new() -> Self {
        let shared = Arc::new(Shared {
            hwnd: 0,
            wake: 0,
            mail: Mutex::default(),
            room: Condvar::new(),
        });
        let (tx, rx) = mpsc::sync_channel(30);
        shared.lock().writer = Some(tx);
        let mut core = Core::new(&shared);
        core.configure(&state("first", 1));
        Self {
            _shared: shared,
            core,
            pipe: rx,
        }
    }
    fn request(&self, method: &str) -> Value {
        let data = self.pipe.try_recv().expect("service request");
        assert!(!data.ack);
        let json: Value = serde_json::from_slice(&data.data).unwrap();
        assert_eq!(json["method"], method);
        json
    }
    fn respond(&mut self, req: &Value, body: Value) {
        let line = format!(
            r#"{{"id":{},"ok":true,"context":{},"result":{}}}"#,
            req["id"], req["context"], body
        );
        let event = decode(line.as_bytes()).unwrap();
        if let Some(response) = self.core.receive(event) {
            self.core.updates.push_back(response);
        }
    }
    fn page(&self, revision: i64, key: &str) -> Value {
        json!({"revision":revision,"day":self.core.day,"dueToday":2,"overdue":1,"doneToday":1,
            "group":"today","more":true,"entries":[{"key":key,"images":[{"id":"img","sha":"sum"}]}]})
    }
    fn reveal(&mut self) {
        let summary = self.request("todo.pending.query");
        assert_eq!(summary["arguments"]["scope"], "summary");
        self.respond(&summary, self.page(11, "ignored"));
        self.core.card_action(
            json!({"action":"visibility","visible":true,"context":self.core.context}),
            0,
        );
        let q = self.request("todo.pending.query");
        assert_eq!(q["arguments"]["scope"], "island");
        self.respond(&q, self.page(11, "a"));
        let packet = self.core.take().unwrap();
        let view = codec::decode(&packet.bytes).unwrap();
        assert_eq!(view["data"]["entries"][0]["key"], "a");
        assert_eq!(view["count"], 3);
    }
}

#[test]
fn stale_picture_cannot_cross_an_unlock_or_device_change() {
    let mut f = Fixture::new();
    f.reveal();
    let mut req = json!({"key":"a","image":"img","sha":"wrong","context":f.core.context});
    f.core.photo(req.clone(), 1);
    assert!(f.pipe.try_recv().is_err());
    assert_eq!(f.core.take().unwrap().bytes, vec![0]);
    req["sha"] = "sum".into();
    f.core.photo(req.clone(), 2);
    let preview = f.request("todo.attach.preview");
    f.respond(&preview, json!({"format":"image","data":"AQID"}));
    assert_eq!(f.core.take().unwrap().bytes, vec![8, 3, 1, 2, 3]);
    f.core.photo(req, 3);
    let pending = f.request("todo.attach.preview");
    f.core.configure(&state("other", 2));
    f.respond(&pending, json!({"format":"image","data":"AQID"}));
    assert_eq!(f.core.take().unwrap().bytes, vec![0]);
    let next = f.request("todo.pending.query");
    f.core.clear();
    f.respond(&next, f.page(12, "b"));
    assert!(!f.core.available() && f.core.todo.data.is_null());
    assert!(f
        .core
        .updates
        .iter()
        .all(|e| e.kind == UPDATE && !flag(&codec::decode(&e.bytes).unwrap(), "enabled")));
}

#[test]
fn pagination_restarts_when_revision_changes() {
    let mut f = Fixture::new();
    f.reveal();
    f.core
        .card_action(json!({"action":"more","context":f.core.context}), 1);
    let req = f.request("todo.pending.query");
    assert_eq!(req["arguments"]["offset"], 1);
    f.respond(&req, f.page(12, "b"));
    let refresh = f.request("todo.pending.query");
    assert_eq!(refresh["arguments"]["offset"], 0);
    f.respond(&refresh, f.page(12, "c"));
    assert_eq!(f.core.todo.data["entries"], f.page(12, "c")["entries"]);
}

#[test]
fn new_task_is_not_submitted_twice_when_a_read_is_in_flight() {
    let mut f = Fixture::new();
    f.reveal();
    f.core
        .card_action(json!({"action":"refresh","context":f.core.context}), 0);
    let initial = f.request("todo.pending.query");
    f.core.card_action(
        json!({"action":"create","context":f.core.context,"content":" 预约会面 ",
        "labels":[" 工作 "],"relatedPerson":"甲","id":"same","minute":555,"day":f.core.day}),
        5,
    );
    let save = f.request("todo.quickCreate");
    assert_eq!(save["arguments"]["details"]["labels"], json!(["工作"]));
    f.respond(&save, json!({"saved":true}));
    f.respond(&initial, f.page(11, "a"));
    let fresh = f.request("todo.pending.query");
    f.respond(&fresh, f.page(13, "b"));
    assert_eq!(f.core.take().unwrap().kind, UPDATE);
    let ack = f.core.take().unwrap();
    assert_eq!((ack.tag, ack.bytes), (5, vec![1]));
    assert!(f.pipe.try_recv().is_err());
}
