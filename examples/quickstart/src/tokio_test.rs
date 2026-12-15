//! Exercise Cancel and Stopping on Tokio with synchronized Adapter Outcomes.

use std::{fmt::Debug, sync::Arc};

use ganzir::{Canceled, ChoicePoint, Envelope, ExitReason, PluginId, Route, Witness};
use ganzir_signal::SignalCommand;
use tokio::sync::Notify;

use super::*;

#[derive(Default)]
struct Script {
    canceled: Notify,
    interrupt: Notify,
    stopping: Notify,
}

struct ScriptedWork {
    script: Arc<Script>,
    items: u8,
}

impl Adapter for ScriptedWork {
    type Ecosystem = Tokio;
    type Command = RequestId<Work>;
    type Outcome = Ready;

    fn execute(&mut self, id: RequestId<Work>, cx: &mut TokioCx<Ready>) {
        let script = Arc::clone(&self.script);
        let reporter = cx.reporter();
        self.items += 1;
        let item = self.items;
        cx.spawn(async move {
            match item {
                1 => script.canceled.notified().await,
                3 => {
                    script.interrupt.notify_one();
                    script.stopping.notified().await;
                }
                _ => {}
            }
            reporter.report(Ready(id));
        });
    }
}

struct ScriptedSignal(Arc<Script>);

impl Adapter for ScriptedSignal {
    type Ecosystem = Tokio;
    type Command = SignalCommand;
    type Outcome = SignalOutcome;

    fn execute(&mut self, _: SignalCommand, cx: &mut TokioCx<SignalOutcome>) {
        let script = Arc::clone(&self.0);
        let reporter = cx.reporter();
        cx.spawn(async move {
            // Bound the test if a regression prevents the third Command.
            let _ = tokio::time::timeout(Duration::from_secs(2), script.interrupt.notified()).await;
            reporter.report(SignalOutcome::Interrupted);
        });
    }
}

struct Observe {
    script: Arc<Script>,
    delivered: Vec<Envelope<Msg>>,
}

impl Witness<Msg> for Observe {
    fn started(&mut self, _: &ganzir::Start<'_>) {}

    fn delivered(&mut self, env: &Envelope<Msg>) {
        // The driver can only deliver the released task's Outcome on a later step.
        match env.msg {
            Msg::Cancel(_) => self.script.canceled.notify_one(),
            Msg::Stopping(_) => {
                self.script.canceled.notify_one();
                self.script.stopping.notify_one();
            }
            _ => {}
        }
        self.delivered.push(env.clone());
    }

    fn commanded<C: Debug>(&mut self, _: PluginId, _: &C) {}
    fn chose(&mut self, _: &ChoicePoint<'_>, _: usize) {}
}

impl ganzir_run::RunWitness<Msg> for Observe {
    fn run_started(&mut self, _: &ganzir_run::RunStart<'_>) {}
}

#[test]
fn tokio_answers_work_open_at_stopping() {
    let script = Arc::new(Script::default());
    let app = App::builder()
        .add_plugin(batch())
        .add_plugin((
            TimedWork::default(),
            ScriptedWork {
                script: Arc::clone(&script),
                items: 0,
            },
        ))
        .add_plugin(ganzir_signal::plugin(ScriptedSignal(Arc::clone(&script))))
        .build()
        .expect("quickstart passes Preflight");
    let mut witness = Observe {
        script,
        delivered: Vec::new(),
    };
    let instance = InstanceId::random().expect("operating system provides entropy");
    let runtime = tokio::runtime::Runtime::new().expect("Tokio runtime");
    let Ok(runtime) = ganzir_tokio::MultiThread::try_from(runtime) else {
        panic!("expected a multi-thread Tokio runtime");
    };
    let run = ganzir_tokio::run(
        runtime,
        app,
        TokioConfig::default(),
        &(),
        instance,
        &mut witness,
    );

    assert_eq!(run.exit, ExitReason::Clean);
    let trace: Vec<_> = witness
        .delivered
        .iter()
        .filter_map(|env| match (&env.msg, env.route) {
            (Msg::Cancellation(c), Route::Response { .. }) if c.how == Canceled::Stopped => {
                Some("stopped")
            }
            (Msg::WorkDone(_), Route::Response { .. }) => Some("completed"),
            (Msg::Stopping(_), _) => Some("stopping"),
            (Msg::Ready(_), _) => Some("ready"),
            _ => None,
        })
        .collect();
    assert_eq!(
        trace,
        [
            "ready",
            "stopped",
            "ready",
            "completed",
            "stopping",
            "ready",
            "stopped"
        ]
    );
}
