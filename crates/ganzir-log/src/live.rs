//! Translate live config Facts into Commands for the log adapter.

use alloc::{borrow::Cow, string::String};

use ganzir::{AdapterFor, Contains, Logic, LogicDefinition, Messages, Out, Wiring};
use ganzir_config_live::LiveConfig;

use crate::LogLevels;

/// Applies live levels from the config plugin through a log adapter.
///
/// It binds its config section at construction and applies a
/// [`LiveConfig<Log>`] only for that section: the Fact is broadcast, so one
/// for another section belongs to another instance.
pub struct Log {
    section: String,
}

/// Adds live logging for the default log config section.
pub fn plugin<A: AdapterFor<Log>>(adapter: A) -> (Log, A) {
    (Log::new(Log::name().into_owned()), adapter)
}

impl Log {
    /// Binds the config section that supplies this plugin's live levels:
    /// its plugin name, or the name `main` gave it with `add_plugin_as`.
    pub fn new(section: impl Into<String>) -> Self {
        Self {
            section: section.into(),
        }
    }

    fn on_config<M: Messages>(&mut self, config: &LiveConfig<Self>, out: &mut Out<M, Self>) {
        if let Some(levels) = config.values_for(&self.section) {
            out.command(*levels);
        }
    }

    fn on_applied<M: Messages>(&mut self, _: &LogLevelsApplied, _: &mut Out<M, Self>) {}
}

impl LogicDefinition for Log {
    type Command = LogLevels;
    type Outcome = LogLevelsApplied;

    fn name() -> Cow<'static, str> {
        "log".into()
    }
}

impl<M> Logic<M> for Log
where
    M: Messages + Contains<LiveConfig<Self>> + Contains<LogLevelsApplied>,
{
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_config).on(Self::on_applied);
    }
}

/// Outcome confirming the log adapter applied both severity thresholds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct LogLevelsApplied;

ganzir_macros::outcome!(LogLevelsApplied);

/// Unit tests: the section binding, one delivery at a time.
#[cfg(test)]
#[allow(clippy::expect_used, reason = "tests")]
mod tests {
    use ganzir_config_live::LiveConfig;

    use super::*;
    use crate::{LogLevel, LogLevels};

    ganzir_macros::messages! {
        enum Msg {
            LiveConfig(LiveConfig<Log>),
            LogLevelsApplied(LogLevelsApplied),
        }
    }

    const QUIET: LogLevels = LogLevels {
        level: LogLevel::Error,
        file_level: LogLevel::Warn,
    };

    fn levels_in(section: &str) -> Msg {
        Msg::LiveConfig(LiveConfig {
            section: section.into(),
            values: QUIET,
        })
    }

    #[test]
    fn it_applies_live_levels_for_its_own_section() {
        let out = ganzir_test::deliver(&mut Log::new("log"), levels_in("log")).expect("wired");
        assert_eq!(out.commands(), [QUIET]);
    }

    #[test]
    fn it_ignores_live_levels_for_another_section() {
        let out =
            ganzir_test::deliver(&mut Log::new("log"), levels_in("log-audit")).expect("wired");
        assert!(out.commands().is_empty());
    }
}
