---
kind: product
parents: [ganzir-log/follow-a-running-application, ganzir-log/find-out-what-went-wrong, ganzir-log/send-logs-to-existing-tools, ganzir-log/compare-two-runs, ganzir-log/readable-plugins-without-logging-code, ganzir-config/change-settings-while-running]
related: [plugin-names, witness-command-type, record-and-replay]
evidence:
  - claim: line-shape
    tier: test
    at: crates/ganzir-log/tests/snapshots.rs::json_carries_the_instance_and_text_does_not
    asserts: "The written text and JSON are compared with complete expected lines."
  - claim: late-line
    tier: test
    at: crates/ganzir-log/tests/snapshots.rs::late_answer_has_no_took
    asserts: "The Late line retains the RID without a duration."
  - claim: no-debug
    tier: test
    at: crates/ganzir-log/tests/no_rust.rs::the_check_catches_debug_output
    asserts: "The negative control demonstrates the generated-payload checker rejects Debug-formatted text."
  - claim: installed-witness-output
    tier: test
    at: crates/ganzir-log-sim/tests/app.rs::real_app_snapshots_both_formats
    asserts: "A simulated application's text and JSON output match the complete text and JSONL fixtures."
  - claim: distinct-members
    tier: test
    at: crates/ganzir-log/tests/map_keys.rs::no_rendered_object_repeats_a_member_name
    asserts: "Generated maps mixing string, integer, bool and char keys render no JSON object with a repeated member name, and fail with MapKey exactly when two keys render the same."
  - claim: live-levels
    tier: test
    at: crates/ganzir-log/tests/live.rs::live_edits_update_stdout_and_file_independently
    asserts: "The stdout and file captures admit debug lines at different times after live edits."
---

# The deterministic log line format

## Scope

Covers the Ganzir log family's line format, level selection and Witness wiring. The serialization requirement applies to the Messages and Commands recorded by this Witness.

## Decision

| Format or behaviour | Stories served |
| --- | --- |
| [Text head](#the-text-head), [RID](#rid-from-a-reply), and [Cancel and Late lines](#cancel-and-late-lines) | [Follow a running application](../stories/follow-a-running-application.md) and [find out what went wrong](../stories/find-out-what-went-wrong.md) by following a Request and its cause across lines. |
| [Serialized payloads](#serialized-payloads), [NAME](#name), [tail](#the-tail), and [Result](#result) | [Readable plugins without logging code](../stories/readable-plugins-without-logging-code.md) and [find out what went wrong](../stories/find-out-what-went-wrong.md). The log displays readable Message and Command payloads without requiring a log call for each one. |
| [Digests](#digest-over), [startup lines](#the-startup-lines), and [Witness routing](#running-the-log) | [Find out what went wrong](../stories/find-out-what-went-wrong.md) by identifying the instance and plugin, and recovering long values when digesting is enabled. |
| [JSON](#json) and [format versioning](#defaults-and-versioning) | [Send logs to existing tools](../stories/send-logs-to-existing-tools.md) with structured records, instance ids, and a versioned schema. |
| [Output defaults](#defaults-and-versioning) and [separate thresholds](#output-levels) | [Follow a running application](../stories/follow-a-running-application.md) with readable terminal output and [find out what went wrong](../stories/find-out-what-went-wrong.md) using a more detailed file. |
| [Deterministic rendering](#deterministic-rendering) | [Compare two runs](../stories/compare-two-runs.md) using the same inputs to the renderer. |
| [Live level changes](#output-levels) | [Change settings while running](../../../../ganzir-config/docs/design-basis/stories/change-settings-while-running.md) by adjusting stdout and file thresholds during a run. |

### Serialized payloads

The renderer produces the versioned text and JSON representations from serde data and has no Rust `Debug` fallback. Adapters can record primitives or use `%` through tracing. The `?` formatter passes Debug text to the subscriber, which records it as a quoted string.

### Deterministic rendering

With the same record inputs, format, and digest history, the renderer produces the same output. Simulation captures use a clock that starts at zero and advances one millisecond per read, so repeated simulations with the same records and clock reads can be compared byte for byte.

### The text head

Eight positional fields, separated by single spaces, with no padding, and `-` for a field that doesn't apply:

```
TIME LEVEL SEQ CAUSE PLUGIN GLYPH NAME RID
```

- `TIME` is UTC with milliseconds (`2026-11-22T06:10:37.882Z`), formatted from Unix milliseconds with integer arithmetic.
- `LEVEL` is `T`, `D`, `I`, `W` or `E`.
- `SEQ` is `#85` for a delivery.
- `CAUSE` is the bare number of the Message being handled.
- `PLUGIN` is `<order>:<name>`, such as `3:demo`, or `-` for the kernel's flow. The order keeps duplicate names distinct ([plugin names](../../../../../docs/design-basis/product/plugin-names.md)). A name that isn't bare by the string rule below is JSON-quoted after the colon: `3:"my plugin"`.
- `NAME` is the innermost variant reached through the wrappers (below), or `-`. An adapter line's NAME is its message text, JSON-quoted.
- `RID` is the Request's number, `r22`.
- `GLYPH` is one of eight:

  | Glyph | Kind |
  |---|---|
  | `→` | Request |
  | `←` | Response (a Cancellation included) |
  | `⊘` (U+2298) | Cancel |
  | `⇠` (U+21E0) | Late answer |
  | `↓` | Command (logic to its adapter) |
  | `↑` | Outcome (adapter back to its logic) |
  | `•` | Fact |
  | `¶` | Adapter line, and the log's own lines |

**Text identifies the instance in the run line.** JSON includes the instance id in each instance record. Give each instance its own text destination or use JSON to distinguish instances sharing a destination.

**A quoted plugin name contains a space** (`3:"my plugin"`). A reader splits the head with the same quote-aware rule it uses for the tail, not on every space.

### NAME

Descent starts at the top of the payload and passes through every newtype variant, newtype struct and `Some`. NAME is the last variant passed or reached, or the last struct's name if there was no variant. The payload's fields from that point on are the tail.

- `Msg::TimerRequested(TimerRequested { when })` gives NAME `TimerRequested` and the tail `when.After=60000`.
- `Msg::ProbeOutcome(ProbeOutcome::Checked { .. })` gives `Checked`.
- `TimeCommand::ReadClock` gives `ReadClock`, with no tail.
- Descent never passes into a `Result`'s `Ok` or `Err`. `Msg::Done(Done(Ok(x)))` gives NAME `Done`, and the tail is `x`'s fields. `Err(e)` gives NAME `Done` with the tail under `err`.

The Message enum's own type name never appears.

### RID from a `Reply`

A payload value encoded as the newtype struct `ganzir::REPLY_TOKEN` represents a `Reply` ([Witness contract](../../../../../docs/design-basis/product/witness-command-type.md)). When there is exactly one such value and the head has no RID, the Reply number becomes the RID and the field leaves the tail. For example, the Sleep Command may render as `2026-11-22T06:10:37.882Z D - 85 0:time ↓ Sleep r22 when.After=60000`. A lone `Reply` inside a list is written `-` (`null` in JSON) instead, so the list keeps its indices. With more than one, RID is `-` and each stays in the tail as a bare number. A RID given in the head, from the route of a Request, Response, Cancel or Late answer, wins. A `Reply` whose number differs from the head's stays in the tail. A map key encoded as a `Reply` stays in the tail as an integer key and does not count toward RID extraction.

### The tail

The tail represents the normalized payload as `key=value` pairs separated by single spaces.

1. Newtypes unwrap: `BatchNumber(7)` is `7`.
2. Struct fields become dotted keys. A unit variant is a value (`result=Merged`). A variant with data becomes a path segment (`when.After=60000`, `write.Close.batch=3`).
3. `Ok` and `Some` are transparent. `None` and `()` are left out. `Err(e)` becomes the segment `err`: `<path>.err="…"`, or `<path>.err.<field>=…` when `e` has fields.
4. A list of scalars is `[a,b]`, and `[]` when empty. Any other list or tuple takes index segments (`items.0.key=…`). An absent element in a list is `-`, so the other elements keep their indices.
5. A string is bare if it matches `[A-Za-z0-9_.:/@+-]+`, and JSON-quoted otherwise, so every line stays one line. The empty string is `""`.
6. Integers stay raw. The one computed field is `took=<n>ms` on a Response, a Cancellation included, and it comes first in the tail.

Beyond those:

- **Strings that read as other values are quoted,** so `id="42"` and `id=42` stay distinct. That covers anything that parses as a number (`NaN`, `inf` and `-inf` included), `true`, `false`, `-`, and anything shaped like a digest (`sha:<8 hex>/<n>B`).
- **Map keys** are strings, integers, bools, `char`s or unit variants. Newtypes and `Some` unwrap, and a `Reply` key becomes its Request number. Building the payload converts each key to its one rendered name: a string, `char` or unit variant is itself, a bool is `true` or `false`, and an integer is its decimal form. Text writes that name as the path segment and JSON as the member name. An unsupported key produces `KeyType` when building the payload. Float keys are refused, since their `.` would read as a separator.
- **No two keys of one map render the same.** Keys that convert to the same name, such as the integer `1` and the string `"1"`, or `true` and `"true"`, produce `MapKey` naming that key when building the payload. So do two struct fields with the same name, as `#[serde(flatten)]` or `#[serde(rename)]` can make. So a payload built by `from_serialize` repeats no path in text and no member in any JSON object. A payload built by hand, with `Payload::new` or `Payload::adapter_line`, is not checked: its maps must keep their own keys distinct.
- **A key segment is JSON-quoted** when it isn't bare or contains a `.`: `m."a.b"=5`, `m."x=1"=5`, `m.""=4`. A segment that reads as a number or a bool stays bare (`m.1=1`, `m.true=1`), since a key has no type beyond its name.
- **`bool`** is `true`/`false`. **A float** uses its shortest round-trip decimal form, with no exponent, and an integral float keeps `.0` (`1.0`), so it never reads as an integer. NaN and the infinities are bare `NaN`, `inf` and `-inf` in text. **Bytes** are a list of integers.
- **A struct, map or `Err(())` left empty** after dropping is `<path>={}`, so the field doesn't vanish.
- **A bare scalar at the top**, after descent, is `value=<v>`.

### `Result`

A `Result` is recognised by serde's own shape: a newtype variant named `Ok` or `Err` of an enum named `Result`. A payload's own enum named `Result` with those variants is treated the same way. The crate docs say so.

### `digest-over`

`digest-over` is opt-in and absent by default. When a limit is set, a string value longer than it is written `sha:<first 8 hex digits of its SHA-256>/<len in bytes>B`, in both outputs. The first time a digest appears, rendering also returns it with the full value. The caller logs these once, at info, as a line with kind `log`, the triggering line's PLUGIN, NAME `"digest"` and the tail `digest=sha:…/…B value="…"`. That line is exempt from `digest-over`, since its point is the full value. The "seen" set is the caller's and is passed in, so the crate stays pure. Two values with the same first 8 hex digits and the same length share a digest, and the second is never reported. That risk is accepted.

### The startup lines

A destination whose threshold admits info receives two startup lines of kind `log`, in the following order.

- The run line has NAME `"run"` and the tail `instance=<uuid> log-format=1`.
- The roster line has NAME `"roster"` and the tail `plugins=[0:time,1:demo,…]`. Plugins appear by order and name, never by type path.

### JSON

The keys are `ts level seq cause plugin kind name rid took_ms instance msg`, in that order.

- `ts` is the same string as `TIME`.
- `level` is a word (`debug`), and so is `kind` (`command`).
- `plugin` is `<order>:<name>` with the raw name, such as `"3:my plugin"`. The name is quoted only in text, where the head is split on spaces. A JSON string is already delimited, and the order is the digits before the first `:`, so the raw name is unambiguous. The roster line's `plugins` list uses the same form.
- `seq`, `cause`, `rid` and `took_ms` are numbers.
- `instance` is the UUID in hyphenated form for records associated with an instance. Events outside an instance omit this key.
- `msg` is a nested object built by the tail's rules: newtypes unwrap, data variants become keys (`{"when":{"After":60000}}`), `Ok` and `Some` are transparent, `None` and `()` are left out, and `Err` becomes `"err"`.
- JSON follows the same NAME, RID and `digest-over` rules as text.
- Absent fields are left out, never `null`. The one `null` is an absent element inside a list.
- JSON writes every map key as its rendered name, a string. A payload built with `from_serialize` has no two keys of one map that render the same, so none of its objects repeats a member name. A hand-built payload is the caller's to keep distinct.
- Nonfinite floats render as the strings `"NaN"`, `"inf"`, or `"-inf"` and share their JSON representation with those strings.

An adapter line's `name` holds its message text, and its `msg` holds its fields.

### Defaults and versioning

The defaults are text on stdout and JSON in a file. `--json` on `main`'s command line switches stdout to JSON (`format_from_args`). `log-format=1` versions the format. Any change to the text head, the glyphs, the tail rules or the JSON shape bumps it, with one recorded exception below.

**The map-key exception.** Ganzir 0.4.0 changed two map-key rules within format 1. A string key that reads as a number or a bool is no longer quoted in text (`m.1=1`, where 0.3.0 wrote `m."1"=1`), and a payload whose map repeats a rendered name fails to build instead of rendering. JSON is unchanged for every payload that still builds. The format stays 1 because JSON is unchanged and, in lines written from 0.4.0 on, a text segment is exactly the JSON member name: bare when it is bare and has no `.`, JSON-quoted otherwise. A reader keeps every field by reading each segment as a string by its exact spelling. It unquotes a quoted segment and keeps a bare one verbatim, never converting it to a number, so `m.01` and `m.1` stay two keys. Lines written before 0.4.0 can hold both `m.1` (an integer key) and `m."1"` (a string key) in one map. A reader of those lines that must keep both fields keys them by their spelling as written, quotes included, instead of merging them.

### Cancel and Late lines

Cancel and Cancellation lines carry the Request type's name in the `request` field. A Late provider answer has its own line with its RID and no `took=` after Detached. A Cancel alone cannot tell a reader whether the provider completed its work.

### Running the log

Installing the Tokio log sets the process tracing subscriber.

The log Witness attaches through the existing runtime interface. It registers
the plugin roster with its sink before the first delivery and writes the run
and roster lines to each destination that admits info. The first-party runtimes carry the instance id in a tracing
span. Their Ecosystems add the plugin's order to each adapter invocation
and carry that span into tasks spawned through `TokioCx::spawn`. The subscriber
routes each event by its nearest instance span and resolves its plugin from
that instance's roster. Events outside an instance go to the default sink.
Routing spans remain available at every configured level.

The Tokio and simulation sinks share this layer and renderer. A sink writes
each destination in its chosen format and keeps that destination's digest
history. The run and roster lines are exempt from `digest-over` so the
instance id and plugin roster are available at startup. A digest report
follows the first successful reference written when the destination admits info.
Tracing fields recorded through the formatting interface are quoted in text,
including values made entirely of bare characters.

### Output levels

Each destination has its own live level. `[log] level` controls stdout and
`file-level` controls the file. The log filters Witness lines and tracing
events by level alone, within its own layer and outputs. It avoids
tracing-subscriber's per-layer filtering, `reload` and `EnvFilter`. Clippy
enforces these restrictions through [`clippy.toml`](../../../../../clippy.toml), where
the lint reasons cite the tracing issues. The log ignores the value of
`RUST_LOG` and checks for its presence only to warn at startup.

## Not promised

- A log is not a recording. It need not hold everything a run needs to be reproduced; reconstructing a run from a log is best effort. Use a recording to reproduce a run exactly.
- Concurrent Adapters may emit records in different orders across runs.
- Digest reports can collide when distinct values have the same recorded prefix and byte length.
- Text identifies an instance through its run line and destination. A stream that mixes instances needs JSON to identify the instance of each record.

## Stability

Format 1 fixes the text head, glyphs, tail rules and JSON shape described here. A change to those rules requires a new format version, except the map-key change recorded under [Defaults and versioning](#defaults-and-versioning). The tracing implementation and sink internals may change.

## Test

Do the full line snapshots and generated payload checks still match format 1, and does every object rendered from a `from_serialize` payload name each member once? A shape change without a format bump, other than the recorded map-key exception, a Debug fallback, ambiguous RID extraction, or a `from_serialize` payload that renders a repeated member name fails. A hand-built payload's repeated keys are its builder's error, not the renderer's.

## Cases

- Pass — JSON includes an instance id on each instance record. Each instance uses a separate destination for text.
- Fail — A Debug fallback would emit Rust punctuation and implementation names for an unencodable payload.
- Pass — A map with the keys `1` and `"1"` fails to build with `MapKey("1")`, so neither output writes `"1"` twice.
- Fail — Writing both entries of such a map would give JSON two members named `"1"`, and a reader may keep only one.

## Rejected

- **Stock `tracing` fmt with `Debug`.** Rejected: it can't be parsed and it leaks Rust.
- **JSON only.** Rejected: it costs two to three times the tokens to read.
- **A separate human format.** Rejected: it is a second thing to maintain.
- **A log-wide `Debug` fallback for values that won't serialize.** Rejected: it would leak exactly what the log exists to hide.
- **An instance id on every text line**, instead of only in JSON. Rejected: a UUID costs its tokens on every read, and one instance per sink is the usual case.
- **`took=` on a Late answer**, measured to its arrival. Rejected: the Request was already closed by `Detached`, so a duration would describe a Request that no longer exists.
- **The plugin as `PluginId` or `PluginLabel` in the head**, instead of plain values. Rejected: those can't be built outside the kernel, and the snapshot tests build heads directly.
- **Bare plugin names always**, splitting the head on spaces. Rejected: The kernel accepts arbitrary plugin names, so a name may hold a space and would shift every later field.
- **A RID from every `Reply`**, such as the first one. Rejected: with two, the line would name one Request and hide the other. RID `-`, with both in the tail, says nothing false.
- **Index segments for every list**, instead of `[a,b]` for scalars. Rejected: `tags.0=a tags.1=b` costs more tokens for the common case, and loses that the value was one list.
- **Keeping each map key's type**, quoting a string key that reads as a number (`m."1"`) to tell it from the integer key. Rejected: JSON member names have no type, so the two keys still collided there. One rendered name per key makes a repeat detectable when the payload is built.
- **Leaving map keys unquoted**, as logfmt does. Rejected: `m.a.b=5` would read as two levels, and `m.x=1=5` can't be split.
- **Dropping an absent list element.** Rejected: it would renumber the other elements. `-` and `null` keep their places.
- **Writing a float NaN as `null` in JSON**, as `serde_json` does. Rejected: `null` would read as "absent". A string is lossy only against the same string.
- **A collision-free digest (more hex digits).** Rejected: 8 hex digits plus the length make a collision unlikely in one log, and each extra digit costs a token on every digested value. The cost of a collision is one unreported value, and it is accepted above.
- **Digesting keys and NAMEs too.** Rejected: they are identifiers a reader needs to see, and long data lives in values.

## Evidence

- **Line shape** (test). The written text and JSON are compared with complete expected lines. [Source](../../../tests/snapshots.rs)
- **Late line** (test). The Late line retains the RID without a duration. [Source](../../../tests/snapshots.rs)
- **No debug** (test). The negative control demonstrates the generated-payload checker rejects Debug-formatted text. [Source](../../../tests/no_rust.rs)
- **Installed Witness output** (test). A simulated application’s text and JSON output match the complete text and JSONL fixtures. [Source](../../../../ganzir-log-sim/tests/app.rs)
- **Distinct members** (test). Generated maps mixing string, integer, bool and char keys render no JSON object with a repeated member name, and fail with `MapKey` exactly when two keys render the same. [Source](../../../tests/map_keys.rs)
- **Live levels** (test). The stdout and file captures admit debug lines at different times after live edits. [Source](../../../tests/live.rs)
