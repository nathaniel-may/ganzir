use super::*;
use crate::{Adapter, Kind, Nil};
use alloc::vec;

enum Here {}
impl Ecosystem for Here {
    type Cx<O> = ();
    type Hub<M> = ();
    type Instant = u64;
    type Duration = u64;

    fn after(at: u64, duration: u64) -> u64 {
        at.saturating_add(duration)
    }

    fn execute<A, M>((): &mut (), _: PluginId, _: &mut A, _: A::Command)
    where
        A: Adapter<Ecosystem = Self>,
        M: Contains<A::Outcome> + Send + 'static,
    {
    }
}

macro_rules! test_messages {
    ($($message:ident = $index:literal),+ $(,)?) => {
        #[derive(Clone)]
        enum Msg {
            $($message($message),)+
        }

        impl Messages for Msg {
            const NAMES: &'static [&'static str] = &[$($message::NAME),+];
            const KINDS: &'static [Kind] = &[$($message::KIND),+];
            const PAIRED: &'static [usize] = &[$($index),+];

            fn index(&self) -> usize {
                match self {
                    $(Self::$message(_) => $index,)+
                }
            }
        }

        $(
            impl Contains<$message> for Msg {
                const INDEX: usize = $index;

                fn inject(message: $message) -> Self {
                    Self::$message(message)
                }

                fn project(&self) -> Option<&$message> {
                    match self {
                        Self::$message(message) => Some(message),
                        _ => None,
                    }
                }
            }
        )+
    };
}

test_messages! {
    Starting = 0,
    Started = 1,
    ShutdownRequested = 2,
    Stopping = 3,
    Cancel = 4,
    Cancellation = 5,
}

#[test]
fn absorb_rejects_unissued_hold_keys_and_rolled_back_counts() {
    let id = PluginId(0);
    let decl = Decl {
        name: "holder".into(),
        type_path: "tests::Holder",
        ..Decl::new(core::any::TypeId::of::<()>())
    };
    let label = decl.label(id);
    let mut driver =
        Driver::<Here, Msg, Nil>::new(Nil, vec![decl], Routes::default(), OrderingLevel::default());
    driver.phase = Phase::Starting;
    let issued_from = 2;
    let initial_request = driver.next_request;
    for (next_hold, holds) in [
        (1, vec![]),
        (3, vec![HoldOp::Place(HoldKey(1), "old")]),
        (3, vec![HoldOp::Place(HoldKey(3), "unissued")]),
        (
            3,
            vec![
                HoldOp::Place(HoldKey(2), "issued"),
                HoldOp::Place(HoldKey(2), "reused"),
            ],
        ),
    ] {
        driver.next_hold = vec![issued_from];
        let emitted = Emitted {
            sent: Vec::new(),
            holds,
            next_hold,
            next_request: initial_request + 1,
        };
        assert_eq!(
            driver.absorb(id, label.clone(), issued_from, 0, emitted),
            Err(Miswired::HoldKeyNotIssued {
                plugin: label.clone()
            })
        );
        assert!(driver.holds.is_empty());
        assert_eq!(driver.next_hold, [issued_from]);
        assert_eq!(driver.next_request, initial_request);
    }
}

#[test]
fn halting_at_a_flow_choice_keeps_the_current_round() {
    #[derive(Default)]
    struct Observed {
        deliveries: usize,
        commands: usize,
        choices: usize,
    }

    impl Witness<Msg> for Observed {
        fn started(&mut self, _: &Start<'_>) {}

        fn delivered(&mut self, _: &Envelope<Msg>) {
            self.deliveries += 1;
        }

        fn commanded<C: core::fmt::Debug + core::any::Any>(&mut self, _: PluginId, _: &C) {
            self.commands += 1;
        }

        fn chose(&mut self, _: &ChoicePoint<'_>, _: usize) {
            self.choices += 1;
        }
    }

    #[derive(Default)]
    struct HaltAtRoundEnd(Option<u64>);

    impl Scheduler for HaltAtRoundEnd {
        fn choose(&mut self, point: &ChoicePoint<'_>) -> Pick {
            if let ChoicePoint::Flow {
                round,
                new_round: true,
                ..
            } = point
            {
                self.0 = Some(*round);
                return Pick::Halt;
            }
            Pick::Index(0)
        }
    }

    let id = PluginId(0);
    let decl = Decl {
        name: "sender".into(),
        type_path: "tests::Sender",
        ..Decl::new(core::any::TypeId::of::<()>())
    };
    let mut driver =
        Driver::<Here, Msg, Nil>::new(Nil, vec![decl], Routes::default(), OrderingLevel::default());
    let mut observed = Observed::default();
    let mut scheduler = HaltAtRoundEnd::default();
    assert!(driver.start(
        &mut observed,
        DriverSettings {
            starting_deadline: None,
            stopping_deadline: None,
            quantum: core::num::NonZeroU32::MIN,
        }
    ));
    driver.enqueue(
        Some(id),
        None,
        Route::Fact { from: Some(id) },
        Msg::ShutdownRequested(ShutdownRequested),
    );
    // Both flows can deliver, and all turns owed in this round were served.
    driver.delivered = vec![0, 0];
    driver.owed = vec![false, false];
    let round = driver.round;

    for _ in 0..3 {
        assert_eq!(
            driver.step(0, [], &mut observed, &mut scheduler),
            Progress::Exited(ExitReason::Halted)
        );
        assert_eq!(driver.round, round);
    }

    assert_eq!(scheduler.0, Some(round));
    assert_eq!(
        (observed.deliveries, observed.commands, observed.choices),
        (0, 0, 0)
    );
}

#[test]
fn a_request_with_no_provider_stops_the_instance_rather_than_count_as_delivered() {
    struct Quiet;

    impl Witness<Msg> for Quiet {
        fn started(&mut self, _: &Start<'_>) {}

        fn delivered(&mut self, _: &Envelope<Msg>) {}

        fn commanded<C: core::fmt::Debug + core::any::Any>(&mut self, _: PluginId, _: &C) {}

        fn chose(&mut self, _: &ChoicePoint<'_>, _: usize) {}
    }

    let id = PluginId(0);
    let decl = Decl {
        name: "requester".into(),
        type_path: "tests::Requester",
        ..Decl::new(core::any::TypeId::of::<()>())
    };
    let mut driver =
        Driver::<Here, Msg, Nil>::new(Nil, vec![decl], Routes::default(), OrderingLevel::default());
    let env = Envelope {
        seq: 0,
        cause: None,
        route: Route::Request { from: id, id: 1 },
        msg: Msg::Cancel(Cancel { request: 0 }),
    };
    let r = driver.deliver(&env, &mut Quiet, &mut crate::schedule::PluginOrder);
    assert!(matches!(
        r,
        Err(ExitReason::Miswired(Miswired::NoProvider {
            request: "Cancel"
        }))
    ));
}
