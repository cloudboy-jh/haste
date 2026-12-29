use super::*;
use crate::agent::model::{ChatStream, ToolSpec};

#[derive(Default)]
struct Recorder(Mutex<Vec<Vec<ChatMessage>>>);

impl ModelClient for Recorder {
    fn model_id(&self) -> &str {
        "same-model"
    }

    fn chat_stream(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<ToolSpec>,
    ) -> BoxFuture<'_, Result<ChatStream>> {
        assert!(tools.is_empty());
        self.0.lock().unwrap().push(messages);
        let events = [
            Ok(StreamEvent::Text("An answer.".into())),
            Ok(StreamEvent::Finish("stop".into())),
        ];
        let stream: ChatStream = Box::pin(futures_util::stream::iter(events));
        Box::pin(async move { Ok(stream) })
    }
}

#[tokio::test]
async fn local_speech_and_observations_do_not_require_a_provider() {
    let model = Provider::default();
    let mut phone = PhoneConversation::default();
    assert!(matches!(
        phone.classify("Hi!", &model),
        PhoneIntent::Reply(_)
    ));
    assert_eq!(
        phone.classify("Hey Haste, help!", &model),
        PhoneIntent::Discover
    );
    for text in [
        "Are you working?",
        "Show my tasks",
        "Hey Haste, could you please show me my tasks?",
        "Please list all of my running tasks for me.",
        "What tasks are running right now?",
        "Check my task status",
    ] {
        assert_eq!(phone.classify(text, &model), PhoneIntent::Status, "{text}");
    }
    for text in [
        "Can you hear me?",
        "Check my microphone",
        "Could you hear me now?",
    ] {
        assert!(
            matches!(phone.classify(text, &model), PhoneIntent::Reply(_)),
            "{text}"
        );
    }
    assert_eq!(
        phone.classify("What can you do?", &model),
        PhoneIntent::Discover
    );
    for text in [
        "How many displays are connected?",
        "How many displays?",
        "What’s running?",
        "What’s playing?",
        "Open a tab in Brave",
        "Open one new tab in Brave",
        "Open Tasks",
        "Show the Tasks app",
        "Show my tasks and open Notes",
    ] {
        assert_eq!(
            phone.classify(&format!("Hey Haste, {text}"), &model),
            PhoneIntent::Command(text.into())
        );
    }
    let PhoneIntent::Question(question) = phone.classify("Hi, what is Rust?", &model) else {
        panic!("knowledge question misrouted");
    };
    assert_eq!(question, "what is Rust?");
    let error = phone.ask(question, &model).await.unwrap_err();
    assert!(error.contains("Sign in") && error.contains("Mac"));
    assert!(matches!(
        phone.classify("Why?", &model),
        PhoneIntent::Reply(_)
    ));
}

#[tokio::test]
async fn follow_ups_are_private_bounded_and_cleared_by_commands_and_expiry() {
    let recorder = Arc::new(Recorder::default());
    let model = Provider::default();
    *model.write().unwrap() = Some(recorder.clone());
    let mut phone = PhoneConversation::default();
    let mut other = PhoneConversation::default();
    other
        .ask("Other phone's question".into(), &model)
        .await
        .unwrap();
    for text in ["What is Rust?", "Why?", "How so?", "Go on", "Tell me more"] {
        let PhoneIntent::Question(question) = phone.classify(text, &model) else {
            panic!("expected a question: {text}");
        };
        assert_eq!(phone.ask(question, &model).await.unwrap(), "An answer.");
    }
    {
        let calls = recorder.0.lock().unwrap();
        assert_eq!(calls[1].len(), 2); // system + this phone's own question
        let context: Vec<_> = calls.last().unwrap()[1..]
            .iter()
            .map(|message| message.content.as_deref().unwrap())
            .collect();
        assert_eq!(
            context,
            [
                "Why?",
                "An answer.",
                "How so?",
                "An answer.",
                "Go on",
                "An answer.",
                "Tell me more"
            ]
        );
    }
    assert!(phone.expires().unwrap() > Instant::now());
    phone.memory.expires = Some(Instant::now());
    assert!(matches!(
        phone.classify("Why?", &model),
        PhoneIntent::Reply(_)
    ));
    assert_eq!(phone.expires(), None);
    assert!(matches!(
        other.classify("Why?", &model),
        PhoneIntent::Question(_)
    ));
    assert!(matches!(
        other.classify("Open Mail", &model),
        PhoneIntent::Command(_)
    ));
    assert!(matches!(
        other.classify("Why?", &model),
        PhoneIntent::Reply(_)
    ));
}

#[tokio::test]
async fn replacing_the_provider_before_dispatch_or_completion_drops_old_context() {
    let model = Provider::default();
    *model.write().unwrap() = Some(Arc::new(Recorder::default()));
    let mut phone = PhoneConversation::default();
    phone.ask("Private question".into(), &model).await.unwrap();
    let PhoneIntent::Question(question) = phone.classify("What is Go?", &model) else {
        panic!("expected a question");
    };
    let replacement = Arc::new(Recorder::default());
    *model.write().unwrap() = Some(replacement.clone());
    phone.ask(question, &model).await.unwrap();
    assert_eq!(replacement.0.lock().unwrap()[0].len(), 2);

    let request = phone.memory.request("Why?".into(), &model, None).unwrap();
    let turn = request.await;
    *model.write().unwrap() = Some(Arc::new(Recorder::default()));
    assert!(phone.memory.finish(turn, &model).is_err());
    assert!(matches!(
        phone.classify("Why?", &model),
        PhoneIntent::Reply(_)
    ));
}
