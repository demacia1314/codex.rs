use super::*;
use tokio::sync::mpsc::UnboundedReceiver;

fn client() -> (Chat, UnboundedReceiver<Value>) {
    let (e, rx) = Engine::test_channel();
    let mut c = Chat::with_engine(e, &Settings::default());
    c.ready = true;
    c.active.id = "previous".into();
    c.draft = "first draft".into();
    (c, rx)
}
fn request(rx: &mut UnboundedReceiver<Value>, method: &str) -> Value {
    std::iter::from_fn(|| rx.try_recv().ok())
        .find(|r| r["method"] == method)
        .unwrap_or_else(|| panic!("Missing {method}"))
}
fn open(c: &mut Chat, rx: &mut UnboundedReceiver<Value>, mode: &str) {
    c.navigate(Thread {
        id: "saved".into(),
        ..Default::default()
    });
    let read = request(rx, "thread/read");
    assert_eq!(read["params"]["includeTurns"], false);
    c.dispatch_packet(
        &Context::default(),
        json!({"id":read["id"],"result":{"thread":{
            "id":"saved","historyMode":mode,"model":"test","cwd":"C:/old","turns":[]
        }}}),
    );
    assert_eq!(c.active.id, "previous");
    assert_eq!(c.draft, "first draft");
}
fn item(turn: &str, id: &str) -> Value {
    json!({"turnId":turn,"item":{"type":"agentMessage","text":id,"phase":"final_answer","id":id}})
}
fn question(turn: &str, id: &str) -> Value {
    json!({"turnId":turn,"item":{"type":"userMessage","id":id,"content":[{"type":"text","text":id}]}})
}
fn respond(c: &mut Chat, req: &Value, data: Value, next: Option<&str>) {
    c.dispatch_packet(
        &Context::default(),
        json!({"id":req["id"],"result":{"data":data,"nextCursor":next}}),
    )
}
fn bodies(c: &Chat) -> Vec<&str> {
    c.entries.iter().map(|r| r.body.as_str()).collect()
}

#[tokio::test]
async fn reads_bounded_pages_across_turn_boundaries_and_keeps_draft_and_echo() {
    let (mut c, mut rx) = client();
    open(&mut c, &mut rx, "paginated");
    let items = request(&mut rx, "thread/items/list");
    assert_eq!(items["params"]["limit"], ITEMS);
    assert_eq!(items["params"]["sortDirection"], "desc");
    respond(&mut c, &items, json!([item("b", "out")]), Some("page2"));
    let headers = request(&mut rx, "thread/turns/list");
    assert_eq!(headers["params"]["itemsView"], "notLoaded");
    respond(
        &mut c,
        &headers,
        json!([
        {"id":"b","durationMs":6728,"status":"completed"},
        {"id":"a","status":"completed"}]),
        None,
    );
    assert_eq!(c.active.id, "saved");
    assert_eq!(bodies(&c), ["out"]);
    assert_eq!(c.entries[0].elapsed, Some(6));
    assert!(c.pages.more());
    c.draft = "next draft".into();
    c.access = engine::Access::Full;
    c.echo = Some(("x".into(), 0));
    c.progress.question = Some(0);
    c.load_older();
    c.load_older();
    let next = request(&mut rx, "thread/items/list");
    assert_eq!(next["params"]["cursor"], "page2");
    assert!(rx.try_recv().is_err());
    respond(
        &mut c,
        &next,
        json!([question("b", "in"), item("a", "one")]),
        Some("page3"),
    );
    assert_eq!(bodies(&c), ["one", "in", "out"]);
    c.load_older();
    let last = request(&mut rx, "thread/items/list");
    respond(&mut c, &last, json!([question("a", "start")]), None);
    assert_eq!(bodies(&c), ["start", "one", "in", "out"]);
    assert_eq!(c.draft, "next draft");
    assert_eq!(c.echo.unwrap().1, 3);
    assert_eq!(c.progress.question, Some(3));
    assert_eq!(c.access, engine::Access::Full);
    assert!(!c.pages.more() && !c.pages.failed && !c.pages.loading());
}

#[tokio::test]
async fn legacy_tail_retries_only_the_failed_page_and_discards_late_replies() {
    let (mut c, mut rx) = client();
    open(&mut c, &mut rx, "legacy");
    let req = request(&mut rx, "thread/turns/list");
    assert_eq!(req["params"]["limit"], LEGACY_TURNS);
    assert_eq!(req["params"]["itemsView"], "full");
    let turn = |id: &str| json!({"id":id,"status":"completed","items":[item(id,id)["item"]]});
    respond(&mut c, &req, json!([turn("c"), turn("b")]), Some("older"));
    assert_eq!(bodies(&c), ["b", "c"]);
    c.load_older();
    let expired = request(&mut rx, "thread/turns/list");
    c.page_reads.values_mut().next().unwrap().started -= TIMEOUT;
    c.poll_pages(&Context::default());
    assert!(c.pages.failed && !c.pages.loading());
    c.load_older();
    let active = request(&mut rx, "thread/turns/list");
    assert_eq!(active["params"]["cursor"], "older");
    respond(&mut c, &expired, json!([turn("late")]), None);
    assert_eq!(bodies(&c), ["b", "c"]);
    respond(&mut c, &active, json!([turn("a")]), None);
    assert_eq!(bodies(&c), ["a", "b", "c"]);
    assert!(!c.pages.more() && !c.pages.failed && !c.busy);
}

#[tokio::test]
async fn a_stale_second_stage_never_activates_or_preloads_the_wrong_target() {
    let (mut c, mut rx) = client();
    open(&mut c, &mut rx, "paginated");
    let items = request(&mut rx, "thread/items/list");
    c.navigate(Thread {
        id: "new".into(),
        ..Default::default()
    });
    respond(&mut c, &items, json!([item("old", "stale")]), None);
    let next = request(&mut rx, "thread/read");
    assert_eq!(next["params"]["threadId"], "new");
    assert!(c.page_reads.len() == 1 && c.active.id == "previous");
    c.dispatch_packet(
        &Context::default(),
        json!({"id":next["id"],"result":{"thread":{"id":"new","turns":[]}}}),
    );
    assert!(c.page_reads.is_empty() && c.entries.is_empty() && c.active.id == "new");
}

#[tokio::test]
async fn paged_reply_handles_empty_turns_and_does_not_repeat_the_terminal_marker() {
    let (mut c, mut rx) = client();
    open(&mut c, &mut rx, "paginated");
    let items = request(&mut rx, "thread/items/list");
    respond(&mut c, &items, json!([item("b", "partial")]), Some("next"));
    let headers = request(&mut rx, "thread/turns/list");
    respond(
        &mut c,
        &headers,
        json!([{"id":"b","status":"interrupted"}]),
        Some("remaining"),
    );
    assert_eq!(c.entries.len(), 2);
    c.load_older();
    let items = request(&mut rx, "thread/items/list");
    respond(
        &mut c,
        &items,
        json!([question("b", "query"), item("a", "begin")]),
        None,
    );
    let headers = request(&mut rx, "thread/turns/list");
    assert_eq!(headers["params"]["cursor"], "remaining");
    respond(
        &mut c,
        &headers,
        json!([{"id":"empty","status":"failed"},{"id":"a","status":"completed"}]),
        None,
    );
    assert_eq!(c.entries.len(), 5);
    assert_eq!(
        c.entries
            .iter()
            .filter(|e| e.end == Some(TurnEnd::Interrupted))
            .count(),
        1
    );
    assert_eq!(
        c.entries
            .iter()
            .filter(|e| e.end == Some(TurnEnd::Failed))
            .count(),
        1
    );
    assert!(!c.pages.more());
}
