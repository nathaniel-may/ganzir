use ganzir::{
    App, Cancel, Canceled, Cancellation, ExitReason, Outside, REPLY_TOKEN, Route,
    ShutdownRequested, Started, Starting, Stopping,
};
use ganzir_ecosystem_sim::{Sim, VirtualTime};
use ganzir_signal::SignalOutcome;
use ganzir_signal_sim::SimSignal;
use ganzir_sim::{Recorder, SimConfig, SimExit, run};
use ganzir_time::{TimeCommand, TimeIs, TimeOutcome, TimerFired, TimerRequested, When};
use ganzir_time_sim::SimTime;
use serde_test::{Token, assert_ser_tokens};

ganzir_macros::messages! {
    #[derive(serde::Serialize)]
    enum Msg {
        TimeIs(TimeIs),
        TimerRequested(TimerRequested),
        TimerFired(TimerFired),
        TimeOutcome(TimeOutcome),
        SignalOutcome(SignalOutcome),
    }
}

#[test]
fn sim_delivers_serializable_messages_from_time_and_signal() {
    for seed in 0..4 {
        let app = App::<Sim, Msg>::builder()
            .add_plugin(ganzir_time::plugin(SimTime))
            .add_plugin(ganzir_signal::plugin(SimSignal::at(VirtualTime(20))))
            .build()
            .expect("passes Preflight");
        let mut recorder = Recorder::new();
        let sim = run(
            app,
            SimConfig {
                seed,
                ..SimConfig::default()
            },
            &mut recorder,
        );
        assert_eq!(sim.exit, SimExit::Exited(ExitReason::Clean), "{sim}");

        let signal_id = recorder
            .delivered()
            .find_map(|envelope| match (&envelope.msg, envelope.route) {
                (Msg::SignalOutcome(_), Route::Outcome { to }) => Some(to),
                _ => None,
            })
            .expect("signal adapter reports an Outcome");
        assert_ser_tokens(&signal_id, &[Token::U64(1)]);

        let messages: Vec<_> = recorder
            .delivered()
            .map(|envelope| serde_json::to_value(&envelope.msg).expect("serializable Message"))
            .collect();
        assert!(messages.contains(&serde_json::json!({"TimeIs":{"now":0}})));
        assert!(messages.contains(&serde_json::json!({"SignalOutcome":"Interrupted"})));
    }
}

#[test]
fn kernel_messages_use_variant_names_and_request_indices() {
    for (msg, expected) in [
        (Msg::Starting(Starting), r#"{"Starting":null}"#),
        (Msg::Started(Started), r#"{"Started":null}"#),
        (
            Msg::ShutdownRequested(ShutdownRequested),
            r#"{"ShutdownRequested":null}"#,
        ),
        (Msg::Stopping(Stopping), r#"{"Stopping":null}"#),
        (
            Msg::Cancel(Cancel { request: 3 }),
            r#"{"Cancel":{"request":3}}"#,
        ),
        (
            Msg::Cancellation(Cancellation {
                request: 3,
                how: Canceled::Detached,
            }),
            r#"{"Cancellation":{"request":3,"how":"Detached"}}"#,
        ),
        (
            Msg::Cancellation(Cancellation {
                request: 3,
                how: Canceled::Stopped,
            }),
            r#"{"Cancellation":{"request":3,"how":"Stopped"}}"#,
        ),
    ] {
        assert_eq!(serde_json::to_string(&msg).unwrap(), expected);
    }
}

#[test]
fn sleep_keeps_json_bytes_and_exposes_the_reply_token() {
    let mut outside = Outside::<Msg>::new();
    for _ in 0..22 {
        outside.pending::<TimerRequested>();
    }
    let (mut time, _) = ganzir_time::plugin(SimTime);
    let out = outside
        .deliver(
            &mut time,
            Msg::TimerRequested(TimerRequested {
                when: When::After(60_000),
            }),
            None,
            false,
        )
        .expect("time handles TimerRequested");
    let [command @ TimeCommand::Sleep { reply, .. }] = out.commands() else {
        panic!("expected one Sleep Command");
    };

    // The JSON bytes use the same bare number as before the newtype.
    assert_eq!(serde_json::to_string(reply).unwrap(), "22");
    assert_eq!(
        serde_json::to_string(command).unwrap(),
        r#"{"Sleep":{"when":{"After":60000},"reply":22}}"#,
    );
    assert_ser_tokens(&reply.id(), &[Token::U64(22)]);
    assert_eq!(REPLY_TOKEN, "$ganzir::Reply");
    assert_ser_tokens(
        command,
        &[
            Token::StructVariant {
                name: "TimeCommand",
                variant: "Sleep",
                len: 2,
            },
            Token::Str("when"),
            Token::NewtypeVariant {
                name: "When",
                variant: "After",
            },
            Token::U64(60_000),
            Token::Str("reply"),
            Token::NewtypeStruct { name: REPLY_TOKEN },
            Token::U64(22),
            Token::StructVariantEnd,
        ],
    );
}
