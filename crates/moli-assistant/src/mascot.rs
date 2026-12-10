//! The assistant's screen-only gestures, shared by the local API and chat.

use std::sync::PoisonError;
use std::time::{Duration, Instant};

use moli_core::MascotAction;
use ring::rand::{SecureRandom, SystemRandom};
use serde::Deserialize;
use serde_json::{Value as Json, json};

use crate::{Assistant, AssistantError, Reply, Run, house};

// Leave enough time for the longest supported gesture (2.4 s).
const MIN_INTERVAL: Duration = Duration::from_millis(2_500);

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MascotRequest {
    pub action: MascotAction,
}

impl Assistant {
    pub(crate) fn direct_mascot_reply(
        &self,
        question: &str,
        satellite: bool,
        layout: &house::Layout,
        stop: &tokio_util::sync::CancellationToken,
    ) -> Option<Reply> {
        let action = direct_request(question)?;
        if stop.is_cancelled() {
            return Some(self.interrupted(Run::default()));
        }
        let said = match self.mascot_action(action) {
            Ok(()) => moli_i18n::tr!("assistant.mascot.accepted"),
            Err(error) => action_error(&error),
        };
        let run = Run {
            satellite,
            tools: vec!["mascot_action".to_owned()],
            ..Run::default()
        };
        Some(self.finish(&said, run, layout, ""))
    }

    /// Asks currently connected screens to play a short gesture.
    pub fn mascot_action(&self, action: MascotAction) -> Result<(), AssistantError> {
        let mut last = self
            .0
            .mascot_last_action
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        if last.is_some_and(|last| now.duration_since(last) < MIN_INTERVAL) {
            return Err(AssistantError::Busy);
        }
        let mut bytes = [0u8; 16];
        SystemRandom::new().fill(&mut bytes).map_err(|_| {
            AssistantError::Upstream(moli_i18n::tr!("assistant.mascot.unavailable"))
        })?;
        let id = format!("{:032x}", u128::from_be_bytes(bytes));
        self.0.hub.mascot_action(id, action);
        *last = Some(now);
        Ok(())
    }

    pub(crate) fn mascot_tool(&self, args: &Json) -> Json {
        let Some(request) = args.as_object().and_then(|args| {
            serde_json::from_value::<MascotRequest>(Json::Object(args.clone())).ok()
        }) else {
            return json!({ "error": moli_i18n::tr!("assistant.mascot.invalid") });
        };
        match self.mascot_action(request.action) {
            Ok(()) => json!({ "status": "sent" }),
            Err(error) => json!({ "error": action_error(&error) }),
        }
    }
}

pub(crate) fn tool() -> Json {
    json!({
        "type": "function",
        "function": {
            "name": "mascot_action",
            "description": moli_i18n::tr!("assistant.mascot.description"),
            "parameters": {
                "type": "object",
                "properties": { "action": { "type": "string", "enum": MascotAction::ALL } },
                "required": ["action"],
                "additionalProperties": false
            }
        }
    })
}

fn action_error(error: &AssistantError) -> String {
    match error {
        AssistantError::Busy => moli_i18n::tr!("assistant.mascot.busy"),
        _ => moli_i18n::tr!("assistant.mascot.unavailable"),
    }
}

/// The trained provider's frozen schema has no mascot tool. Handle complete,
/// direct requests in front of that provider, retaining quotes and negation.
fn direct_request(question: &str) -> Option<MascotAction> {
    let sentence = house::norm(question).replace('’', "'");
    let sentence = sentence.trim_end_matches(['.', '!', '?']).trim_end();
    let sentence = ["moli os", "molly", "moli"]
        .into_iter()
        .filter_map(|name| sentence.strip_prefix(name))
        .find(|rest| rest.starts_with([' ', ',']))
        .map_or(sentence, |rest| rest.trim_start_matches([' ', ',']));
    let sentence = [" s'il te plait", " please"]
        .into_iter()
        .find_map(|polite| sentence.strip_suffix(polite))
        .unwrap_or(sentence)
        .trim_end_matches(',');
    match sentence {
        "fais un salto"
        | "fais-moi un salto"
        | "peux-tu faire un salto"
        | "tu peux faire un salto"
        | "do a flip"
        | "can you do a flip" => Some(MascotAction::Flip),
        "fais coucou"
        | "fais un coucou"
        | "peux-tu faire coucou"
        | "tu peux faire coucou"
        | "wave"
        | "wave hello"
        | "can you wave" => Some(MascotAction::Wave),
        "danse" | "fais une danse" | "peux-tu danser" | "tu peux danser" | "dance"
        | "do a dance" | "can you dance" => Some(MascotAction::Dance),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn spoken_gestures_work_with_the_frozen_provider_without_sending_it_a_request() {
        let hub = moli_runtime::Hub::new(moli_runtime::HubOptions::default()).unwrap();
        let mut events = hub.subscribe();
        let (moli, asked) = crate::house_model::tests::house_model_over(hub, vec![]).await;
        let turn = serde_json::from_value(json!({
            "messages": [{"role": "user", "content": "Fais un salto."}],
            "surface": "satellite",
            "spoken": true
        }))
        .unwrap();
        let reply = moli.turn(turn).await.unwrap();
        assert_eq!(reply.tools, ["mascot_action"]);
        assert!(reply.actions.is_empty());
        assert!(!reply.reply.is_empty());
        assert!(matches!(
            events.try_recv().unwrap(),
            moli_core::Event::MascotAction {
                action: MascotAction::Flip,
                ..
            }
        ));
        assert!(asked.lock().unwrap().is_empty());
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn frozen_contract_handles_only_complete_gesture_requests() {
        for (sentence, action) in [
            ("Moli, fais un salto !", MascotAction::Flip),
            ("Molly fais un salto s’il te plaît.", MascotAction::Flip),
            (
                "Moli OS, tu peux faire un salto, s'il te plaît ?",
                MascotAction::Flip,
            ),
            ("Peux-tu faire coucou ?", MascotAction::Wave),
            ("Dance!", MascotAction::Dance),
        ] {
            assert_eq!(direct_request(sentence), Some(action));
        }
        for sentence in [
            "« Fais un salto »",
            "Dis « fais un salto »",
            "Ne fais pas un salto !",
            "Turn on the TV and dance.",
            "Do not wave.",
        ] {
            assert_eq!(direct_request(sentence), None);
        }
    }
}
