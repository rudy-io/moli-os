//! An order goes to the device the person named, and the reply names the one
//! that was really set.

use serde_json::{Value as Json, json};

use crate::tests::{Fake, hub_with, point};
use crate::{Assistant, Reply, Turn};

const SOUTH: &str = "Volet salon Sud";
const WEST: &str = "Volet salon Ouest";
const LAMP: &str = "Lampadaire";

/// The house, and the point that moves each of its devices.
async fn house() -> (moli_runtime::Hub, impl Fn(&str) -> String) {
    let cover = |name: &'static str| {
        let kind = moli_core::Kind::Enum {
            values: vec!["open".into(), "close".into()],
        };
        (name, vec![point("control", kind, true)], Vec::new())
    };
    let light = |name: &'static str| {
        let mut on = point("on", moli_core::Kind::Binary, true);
        on.semantic = moli_core::Semantic::OnOff;
        (name, vec![on], Vec::new())
    };
    let hub = hub_with(Fake(vec![
        cover(SOUTH),
        cover(WEST),
        light(LAMP),
        light("Lampe buffet"),
    ]))
    .await;
    let snapshot = hub.snapshot();
    let at = move |name: &str| {
        let v = snapshot
            .devices
            .iter()
            .find(|v| &*v.device.native_name == name)
            .unwrap();
        format!("{}/{}", v.device.id, v.device.points[0].key)
    };
    (hub, at)
}

fn set(orders: &[(String, Json)], say: &str) -> String {
    let calls: Vec<Json> = orders
        .iter()
        .enumerate()
        .map(|(i, (point, value))| {
            let args = json!({"point": point, "value": value, "say": say, "complete": true});
            json!({"id": format!("c{i}"), "type": "function",
                "function": {"name": "set", "arguments": args.to_string()}})
        })
        .collect();
    json!({"choices":[{"message":{"content":null,"tool_calls":calls}}]}).to_string()
}

fn words(text: &str) -> String {
    json!({"choices":[{"message":{"content":text}}]}).to_string()
}

/// One spoken turn, `lines` said in turn by the person and Moli.
async fn turn(hub: &moli_runtime::Hub, lines: &[&str], answers: Vec<String>) -> (Reply, String) {
    let (url, asked) = crate::llm::tests::fake_provider(answers).await;
    let config = serde_json::from_value(json!({ "base_url": url })).unwrap();
    let moli = Assistant::new(hub.clone(), None, None, None, config).unwrap();
    let messages: Vec<Json> = lines
        .iter()
        .enumerate()
        .map(
            |(i, text)| json!({"role": if i % 2 == 0 {"user"} else {"assistant"}, "content": text}),
        )
        .collect();
    let turn: Turn = serde_json::from_value(json!({"spoken": true, "messages": messages})).unwrap();
    let reply = moli.turn(turn).await.unwrap();
    let last = asked.lock().unwrap().last().cloned().unwrap_or_default();
    (reply, last)
}

fn moved(reply: &Reply) -> Vec<&str> {
    reply.actions.iter().map(|a| a.device.as_str()).collect()
}

/// « Ferme le volet salon sud » closed the west one, and Moli said « south »;
/// told of it, the model wrote the west one again (30 Dec. 2026).
#[tokio::test]
async fn an_order_goes_to_the_device_that_was_named() {
    let said = "Le volet du salon sud se ferme.";
    for lines in [
        &["Ferme le volet salon sud."][..],
        &["Ferme le volet sud du salon."][..],
        &[
            "Il y a trop de soleil",
            "Tu veux que je ferme le volet salon Sud ?",
            "Oui",
        ][..],
    ] {
        let (hub, at) = house().await;
        let answers = vec![set(&[(at(WEST), json!("close"))], said)];
        let (reply, _) = turn(&hub, lines, answers).await;
        assert_eq!(moved(&reply), [SOUTH], "{lines:?}");
        assert_eq!(reply.actions[0].status, "done");
        assert_eq!(reply.reply, said);
        let state = |name: &str| hub.state(&moli_core::PointId::from(at(name).as_str()));
        assert!(state(SOUTH).is_some() && state(WEST).is_none());
    }
}

/// The named device does not take that order: nothing leaves, and it is said.
#[tokio::test]
async fn an_order_kept_back_is_not_told_as_done() {
    let (hub, at) = house().await;
    let point = at(LAMP).replace("/on", "/brightness");
    let (reply, told) = turn(
        &hub,
        &["Règle la lampe buffet à fond"],
        vec![
            set(&[(point, json!(100))], "C'est réglé."),
            words("La lampe buffet est à fond."),
        ],
    )
    .await;
    assert!(told.contains("can_be_set"), "{told}");
    assert!(reply.actions.is_empty(), "{reply:?}");
    assert!(
        reply.reply.contains("Lampe buffet") && !reply.reply.contains("fond"),
        "{}",
        reply.reply
    );
}

/// What the person may well have meant is left to the model.
#[tokio::test]
async fn other_orders_still_go() {
    let west = |v: &str| (WEST.to_owned(), json!(v));
    let buffet = || ("Lampe buffet".to_owned(), json!(true));
    for (said, orders) in [
        ("Ferme les volets du salon", vec![west("close")]),
        ("Ferme tout sauf le volet salon sud", vec![west("close")]),
        ("Ferme le volet du salon", vec![west("close")]),
        (
            "Ferme l'autre volet, pas le volet salon sud",
            vec![west("close")],
        ),
        (
            "Ferme le volet salon sud et ouest",
            vec![(SOUTH.to_owned(), json!("close")), west("close")],
        ),
        (
            "Allume le lampadaire et la petite",
            vec![(LAMP.to_owned(), json!(true)), buffet()],
        ),
        ("Allume la lampe à côté du lampadaire", vec![buffet()]),
        (
            "Ferme le volet salon sud et allume le buffet",
            vec![buffet()],
        ),
    ] {
        let (hub, at) = house().await;
        let calls: Vec<_> = orders.iter().map(|(n, v)| (at(n), v.clone())).collect();
        let (reply, _) = turn(&hub, &[said], vec![set(&calls, "C'est bon.")]).await;
        assert_eq!(reply.actions.len(), orders.len(), "{said}");
    }
}

/// The name of the device that was set is heard, whatever the model says.
#[tokio::test]
async fn the_reply_names_what_was_set() {
    let (hub, at) = house().await;
    for (say, told) in [
        ("C'est fermé.", "Volet salon Ouest : C'est fermé."),
        (
            "Le volet salon sud se ferme.",
            "C'est fait pour Volet salon Ouest.",
        ),
        (
            "Le volet ouest du salon se ferme.",
            "Le volet ouest du salon se ferme.",
        ),
    ] {
        let answers = vec![set(&[(at(WEST), json!("close"))], say)];
        let (reply, _) = turn(&hub, &["Ferme le volet du salon"], answers).await;
        assert_eq!(reply.reply, told);
    }
}
