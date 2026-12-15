//! A completed turn can leave a long-running command in Core. Before a client
//! requests an automatic restart, ask the existing Core (also across upgrades)
//! about all loaded threads, including those outside the visible project list.
//! The client uses numeric request IDs. Private string IDs don't disturb the
//! saved sequence or consume another tab's response.
use super::*;

const ID: &str = "codex-rs-restart-";

pub(super) fn is_reply(packet: &Value) -> bool {
    packet.get("method").is_none() && packet["id"].as_str().is_some_and(|id| id.starts_with(ID))
}

struct Probe<'a, W> {
    out: &'a mut W,
    replies: &'a mut mpsc::Receiver<Value>,
    deadline: tokio::time::Instant,
    buffer: Vec<u8>,
}

impl<W: AsyncWrite + Unpin> Probe<'_, W> {
    async fn call(&mut self, method: &str, params: Value) -> Result<Option<Value>> {
        let id = format!("{ID}{}", uuid::Uuid::new_v4().simple());
        let request = json!({"method":method,"id":id,"params":params});
        // A timeout must never interrupt a framed write on a shared stream.
        write(self.out, &request, &mut self.buffer).await?;
        while let Ok(Some(mut reply)) =
            tokio::time::timeout_at(self.deadline, self.replies.recv()).await
        {
            if reply["id"] == id {
                return Ok(reply.get_mut("result").map(Value::take));
            }
        }
        Ok(None)
    }
}

pub(super) async fn idle(
    out: &mut (impl AsyncWrite + Unpin),
    replies: &mut mpsc::Receiver<Value>,
) -> Result<bool> {
    let mut probe = Probe {
        out,
        replies,
        deadline: tokio::time::Instant::now() + Duration::from_secs(3),
        buffer: Vec::new(),
    };
    let mut cursor = None;
    loop {
        let Some(page) = probe
            .call("thread/loaded/list", json!({"limit":32,"cursor":cursor}))
            .await?
        else {
            return Ok(false);
        };
        let Some(threads) = page["data"].as_array() else {
            return Ok(false);
        };
        for thread in threads {
            let Some(id) = thread.as_str().filter(|s| !s.is_empty()) else {
                return Ok(false);
            };
            let Some(list) = probe
                .call(
                    "thread/backgroundTerminals/list",
                    json!({"limit":1,"threadId":id}),
                )
                .await?
            else {
                return Ok(false);
            };
            if !list["data"].as_array().is_some_and(Vec::is_empty) || !list["nextCursor"].is_null()
            {
                return Ok(false);
            }
        }
        if page["nextCursor"].is_null() {
            return Ok(true);
        }
        let Some(next) = page["nextCursor"].as_str().filter(|s| !s.is_empty()) else {
            return Ok(false);
        };
        if cursor.as_deref() == Some(next) || tokio::time::Instant::now() >= probe.deadline {
            return Ok(false);
        }
        cursor = Some(next.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn private_checks_cover_all_pages_without_consuming_regular_replies() {
        assert!(!is_reply(&json!({"id":77,"result":{}})));
        assert!(!is_reply(
            &json!({"id":"codex-rs-restart-tag","method":"turn/started"})
        ));
        for (last, allowed) in [
            (json!({"result":{"data":[]}}), true),
            (json!({"result":{"data":[{"processId":"web"}]}}), false),
            (json!({"result":{"data":[],"nextCursor":"more"}}), false),
            (json!({"error":{"code":-32601}}), false),
            (json!({"result":{}}), false),
        ] {
            let (mut output, peer) = tokio::io::duplex(4096);
            let (tx, mut rx) = mpsc::channel(8);
            let worker = async {
                let mut input = BufReader::new(peer);
                let mut buf = Vec::new();
                for (i, mut reply) in [
                    json!({"result":{"data":["first"],"nextCursor":"next"}}),
                    json!({"result":{"data":[]}}),
                    json!({"result":{"data":["parked"]}}),
                    last,
                ]
                .into_iter()
                .enumerate()
                {
                    let request = read(&mut input, &mut buf).await.unwrap();
                    if i == 2 {
                        assert_eq!(request["params"]["cursor"], "next");
                    }
                    if i == 3 {
                        assert_eq!(request["params"]["threadId"], "parked");
                    }
                    reply["id"] = request["id"].clone();
                    assert!(is_reply(&reply));
                    tx.send(json!({"id":"codex-rs-restart-old","result":{"data":[]}}))
                        .await
                        .unwrap();
                    tx.send(reply).await.unwrap();
                }
            };
            let (r, ()) = tokio::join!(idle(&mut output, &mut rx), worker);
            assert_eq!(r.unwrap(), allowed);
        }
    }
}
