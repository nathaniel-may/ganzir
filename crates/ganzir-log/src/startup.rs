//! The two lines a log writes when an instance starts: the run line, then
//! the roster line.

use alloc::string::String;
use core::fmt::Write;

use ganzir_run::InstanceId;

use crate::format::Format;
use crate::head::{Head, Kind, Level, PluginRef};
use crate::value::Name;
use crate::{json, scalar, text};

/// The log format's version, written on the run line as `log-format=1`.
/// Any change to the text head, the glyphs, the tail rules or the JSON
/// shape bumps it.
pub const LOG_FORMAT: u32 = 1;

fn startup_head(time_ms: u64, instance: InstanceId) -> Head<'static> {
    Head {
        instance: Some(instance),
        ..Head::new(time_ms, Level::Info, Kind::Log)
    }
}

/// The run line, written first: kind `log`, level info, NAME `"run"`, and
/// the tail `instance=<uuid> log-format=1`.
///
/// # Examples
///
/// ```
/// use ganzir_log::{Format, run_line};
/// use ganzir_run::InstanceId;
///
/// let instance = InstanceId::from_seed(7);
/// assert_eq!(
///     run_line(Format::Text, 0, instance),
///     format!("1970-01-01T00:00:00.000Z I - - - ¶ \"run\" - instance={instance} log-format=1"),
/// );
/// ```
pub fn run_line(format: Format, time_ms: u64, instance: InstanceId) -> String {
    let head = startup_head(time_ms, instance);
    let name = Name::Text("run".into());
    match format {
        Format::Text => {
            let mut out = text::head(&head, &name, None);
            let _ = write!(out, " instance={instance} log-format={LOG_FORMAT}");
            out
        }
        Format::Json => {
            let mut out = json::head(&head, &name, None);
            let _ = write!(
                out,
                ",\"msg\":{{\"instance\":\"{instance}\",\"log-format\":{LOG_FORMAT}}}}}"
            );
            out
        }
    }
}

/// Renders the plugin roster as the second startup record.
///
/// The info record has kind `log`, name `"roster"`, and a tail such as
/// `plugins=[0:time,1:demo]` with the order and name of each plugin. A name that isn't
/// bare is JSON-quoted after the colon in text (`3:"my plugin"`). In JSON
/// each entry is a string holding the raw name (`"3:my plugin"`).
pub fn roster_line(
    format: Format,
    time_ms: u64,
    instance: InstanceId,
    plugins: &[PluginRef<'_>],
) -> String {
    let head = startup_head(time_ms, instance);
    let name = Name::Text("roster".into());
    match format {
        Format::Text => {
            let mut out = text::head(&head, &name, None);
            out.push_str(" plugins=[");
            for (i, plugin) in plugins.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                scalar::plugin(&mut out, plugin.order, plugin.name);
            }
            out.push(']');
            out
        }
        Format::Json => {
            let mut out = json::head(&head, &name, None);
            out.push_str(",\"msg\":{\"plugins\":[");
            let mut label = String::new();
            for (i, plugin) in plugins.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                label.clear();
                scalar::plugin_json(&mut label, plugin.order, plugin.name);
                scalar::json_str(&mut out, &label);
            }
            out.push_str("]}}");
            out
        }
    }
}
