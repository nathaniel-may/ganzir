# Ganzir

A Rust library for building and replaying message-driven applications from plugins composed at compile time. This glossary covers Ganzir's own language. Plugins that define work add their own terms.

## Ecosystem

**Maintainers**:
Whoever owns Ganzir and decides what goes into it, whether one person, a team, or another entity that takes it over.
_Avoid_: owner, upstream (when meaning the maintainers)

**Library author**:
Whoever publishes plugins, runtimes or Ecosystems for other applications to import. The maintainers are the library author of everything first-party. The role belongs to a crate, not a person.
_Avoid_: plugin author, runtime author, package maintainer

**Application author**:
Whoever owns an application, including any plugins and runtimes they write only for it.
_Avoid_: user, application builder, factory author, factory builder

**Local**:
Of a plugin or runtime: part of one application's own workspace and imported by no other application. It carries no semver duty.
_Avoid_: private, internal

**Published**:
Of a plugin or runtime: released for other applications to import. A breaking change bumps the minor version before 1.0 and the major version from 1.0 onward ([Message enum](architecture/message-enum-written-out.md)).
_Avoid_: public, shared, third-party

**Breaking change**:
A change after which code that relied only on what a release promised stops compiling or behaves differently. Changing something a product leaf lists as Not promised is not a breaking change.
_Avoid_: incompatible change, API break (when the change is to behavior)

**Upstream**, **downstream**:
Relative positions along a dependency: a crate is downstream of every crate it depends on, and upstream of every crate that depends on it.

## Composition

**Ganzir**:
The project and its repository. Everything in it is the kernel, first-party or an example. In prose, Ganzir names the whole project and the `ganzir` package is the kernel.
_Avoid_: the library

**Kernel**:
The `ganzir` crate: the mechanism and expressive power every application shares, which leaves an application free to supply a competing implementation of everything else ([admission](principles.md#admission)).
_Avoid_: Ganzir (when meaning the kernel)

**First-party**:
Anything Ganzir ships besides the kernel and the examples, such as runtimes, `ganzir-requests` and plugins. An application may use, replace or ignore each one.
_Avoid_: built-in, standard library, batteries

**Example**:
An application or plugin in Ganzir that exists to be read and copied, not depended on.
_Avoid_: template (when meaning a dependency), sample

**Application**:
A user's own program built on Ganzir, made by composing plugins at compile time. In the kernel, an `AppBuilder` is what plugins are added to, and the `App` it builds is the checked application a runtime takes. Neither is the program.
_Avoid_: App or AppBuilder (when meaning the program itself), instance (when meaning the program itself), factory

**Instance**:
One run of an application, from start to exit. A restart is a new instance, and a single application can run as many instances at once across many machines.
_Avoid_: Node, server, deployment, factory instance

**Instance id**:
The identifier of one instance, made once by `main` before the application starts: from entropy, or in the sim from the seed. It means nothing except as a label.
_Avoid_: run id, session

**Plugin**:
The compile-time unit of composition added to an application. It has a pure logic half and, optionally, an adapter half.
_Avoid_: Adapter (when meaning the whole unit), extension, module

**Plugin name**:
The name a plugin declares, which an application may override when it adds the plugin. It labels the plugin in config, logs and the kernel's reports. Nothing guarantees it is unique: the plugin's order in its application is what identifies it.
_Avoid_: section name, plugin id, label

**Plugin roster**:
The finished application's plugin labels, logic type identities and declared Message inputs. Each composition check sees it at Preflight, and every Witness receives it at instance start.
_Avoid_: registry, manifest

**Adapter**:
The effectful half of a plugin: the only part that touches the outside world.
_Avoid_: Plugin (when meaning only the effectful half), driver, connector

**Runtime**:
The interchangeable engine that runs an instance: it supplies concurrency, time and IO, and chooses delivery policy, while the driver enforces the guarantees.
_Avoid_: Executor, scheduler

**Ecosystem**:
The family of runtimes and libraries an adapter is written for, such as tokio, std threads, or simulation. An application runs in exactly one Ecosystem.
_Avoid_: Flavor, backend, platform

**Driver**:
The part of the kernel that every runtime uses to run plugins: it enforces the guarantees plugins depend on (Request routing and cancellation, fair delivery across flows, the ordering level, Lifecycle order, Holds and phase deadlines) and nothing else.
_Avoid_: Event loop, engine

**Choice point**:
A place where the driver has more than one valid next step: which eligible flow delivers next, which of a Fact's handlers sees it next, or which plugin's oldest waiting Command runs next. The driver lists the options, all of which keep fair flows and the ordering level, with option 0 always plugin order, and a scheduler picks one or halts the instance ([choice points](architecture/choice-points.md)).
_Avoid_: Decision, branch, interleaving (for one choice)

**Scheduler**:
What picks an option or halts the instance at a choice point, passed to every step by the runtime. Production uses plugin order. Simulation picks from its seed or replays a recorded run's choices, halting on divergence. Each selected option preserves [order independence](principles.md#order-independence).
_Avoid_: Strategy, policy, executor, delivery order

## Messages

**Message**:
A typed value flowing through an application's single queue. Every Message is a Fact, a Request, a Response or an Outcome.
_Avoid_: Event, effect (as separate channels)

**Queue**:
The single route by which every Message is delivered. Messages wait in flows, and the queue delivers them one at a time, in an order the application's ordering level allows.
_Avoid_: Stream, log, delivery order (the order is what the queue gives, not a thing of its own; which valid order it gives is the scheduler's choice, see [choice points](architecture/choice-points.md))

**Flow**:
One sender's waiting Messages, delivered in that sender's order. Every plugin has one flow, holding both the Messages its handlers emit and its Outcomes, and the kernel has one for its own Messages. The queue serves the flows in turn, so a plugin that floods its flow delays only itself. The term is borrowed from fair queueing (DRR, fq_codel).
_Avoid_: Lane, channel, partition, mailbox, message group

**Fact**:
A Message stating that something happened. It is delivered to every handler for its type, of which there may be none, except as a Confirmation, which reaches only the plugin that named it.
_Avoid_: Event, notification, broadcast

**Delivered**:
Of a Message: taken off its flow by the driver and passed to every handler it reaches, each of which has returned. A Fact nobody handles, and an answer on `Route::Late`, is delivered when it is taken off its flow, with no handler run.
_Avoid_: received, processed, handled (when meaning all of a Message's handlers)

**Confirmation**:
A Fact value a plugin names when it sends a Fact with `send_then`. The driver delivers it to that plugin alone once the sent Fact is delivered and every Message its handlers sent while handling it is delivered.
_Avoid_: acknowledgment, ack, callback, barrier

**Request**:
A Message asking for something to be done. It is delivered to exactly one handler, and its response goes back only to the plugin that asked.
_Avoid_: Command, effect, call

**Response**:
A Message answering a Request, delivered only to the plugin that sent the Request, which receives it as an Answer. Each Response type answers exactly one Request type.
_Avoid_: Reply, result, return value

**Session**:
An open Request that both its requester and its provider key their state by, through its `RequestId`, so each Request naming it updates that session's entry alone. Anyone holding the id can name it, so the id is shared only between the two ends. The provider keeps it open by withholding its answer, and the requester ends it with a Cancel. Its id stays out of Facts, which every handler of their type would see.
_Avoid_: connection, subscription, origin

**Answer**:
A Request's one terminal answer, as its requester's Response handler receives it: the Response, or a cancellation. Whichever of the provider's answer and the requester's Cancel the driver absorbs first decides which. Every requester handles both ([request lifecycle](product/request-lifecycle.md)).
_Avoid_: Result, reply, return value

**Cancel**:
A requester's withdrawal of a Request it sent. Any Request can be canceled. A Cancel gets no answer of its own, and a second Cancel of the same Request does nothing. If the provider wires a cancel handler, which takes the Request's Reply, it sees the first Cancel while the Request is open and may stop the work; otherwise the requester is answered Detached at once.
_Avoid_: Abort, kill, revoke, cancellation (when meaning the Cancel)

**Cancellation**:
A Request's end without its Response: Stopped or Detached. It is the Request's one terminal answer, and the requester reads it as its Answer's `Canceled` arm.
_Avoid_: Cancel (when meaning the answer), abort, failure

**Stopped**:
The cancellation a provider reports once it has confirmed its work stopped before finishing: after the provider's cancel handler has run, or during Stopping without a Cancel. A requester that never cancels can still get it, on shutdown.
_Avoid_: Abandoned (a protocol's own Response), aborted, killed

**Detached**:
The cancellation that says nobody stopped the work, which may run on: the provider has no cancel handler, or its cancel handler passed the Cancel on. Only a requester that canceled gets it.
_Avoid_: Abandoned, orphaned, dropped

**Late answer**:
A provider's Response or Stopped for a Request the driver had already answered Detached. It is delivered to no handler, and Witnesses see it on its own route (`Route::Late`), so no Request has two terminal answers.
_Avoid_: Dropped Response, stale reply

**Pending**:
Of a Request, from its requester's side: sent, and its one terminal answer (its Response or a Canceled, Detached included) not yet delivered to the requester. The kernel keeps no list of pending Requests: a requester keeps its own, such as `ganzir-requests`' `SentRequests`.
_Avoid_: In flight, outstanding

**Command**:
An instruction a plugin's logic gives its own adapter. A Command never enters the queue and no other plugin can see it, but Witnesses do.
_Avoid_: Request, effect, job

**Outcome**:
A Message carrying what an adapter did or found back to its own plugin's logic. It is routed to no other plugin, though Witnesses see it. Outcomes are how the outside world enters an application.
_Avoid_: Response, result, callback, event

**Hub**:
Where Outcomes wait after an adapter reports them, until they enter the application. Each Ecosystem defines its own Hub and the runtime holds it; at every step the runtime hands the driver everything that had arrived in it when the step began, and the driver puts each Outcome on its owner's flow. Nothing in the Hub has been delivered yet or seen by a Witness.
_Avoid_: Inbox, mailbox, channel

**Handler**:
A plugin's receiver for specific Message types, free to emit Messages in response. Each Request type has exactly one handler; a Fact type has any number.
_Avoid_: Listener, subscriber, consumer

**Witness**:
A receiver that sees every Message in delivery order, every Command, and every choice a scheduler made, and can never emit anything or handle a Request. Used for logging, recording and replay.
_Avoid_: Observer (Bevy's observers can act), tap, sink, listener

**Preflight**:
The check made by building an application, before it runs, that its plugins fit together: every Request type has exactly one handler, every Outcome is handled, and the application's ordering level satisfies every plugin. Each plugin can also check the finished composition and report problems.
_Avoid_: Validation, health check

**Ordering level**:
How strictly an application orders Message delivery: strict serializable (the default), serializable, or causal. Each plugin declares the weakest level it tolerates.
_Avoid_: Consistency mode, delivery guarantee

## Lifecycle

**Lifecycle**:
The phases an instance passes through from start to exit (Building, Starting, Running, Stopping, Exited), owned and sequenced by the kernel.

**Bootstrap config**:
What an application's `main` gives the runtime and plugins before Building: the driver's and runtime's settings and each plugin's startup config (its own part of the bootstrap config). It reaches plugins as plain data through their constructors, never as Messages, and the values that ran are recorded through the Witness when the instance starts.
_Avoid_: Env config

**Hold**:
A plugin's declared claim that it still has setup to finish while the instance is Starting, or cleanup to finish while it is Stopping. The instance does not move on while any hold remains, unless that phase's deadline passes. A shutdown request does not cut a Starting hold short: it only bounds how long Starting may still wait.
_Avoid_: Lock, veto, drain, readiness check

## Testing

**World**:
Everything outside an application that an explored test models, as one value of the author's own type. It outlives an instance, and simulated adapters open it while they carry out a Command ([fault exploration](product/fault-exploration.md)).
_Avoid_: environment, state, database, fixture

**Fault**:
Something that goes wrong around an instance without the application being at fault: a power loss, a freeze, in which the instance stands still while time passes, a late Outcome, a stop by the operator, or a second instance on the same World.
_Avoid_: failure (which is a failing test), error, chaos, crash (when meaning a power loss)

**Exploration**:
All the runs of one example test: one without a Fault, then one for each combination of Faults in each place. Each run builds the World anew.
_Avoid_: fuzzing, model checking, replay

**Moment**:
The work that an instance does at one reading of the virtual clock, until it is idle. It has no length. A Fault can cut it short, and a late Outcome comes in after it.
_Avoid_: instant, tick, step

**Late Outcome**:
An Outcome that a Fault holds back once it is due, so that it arrives later, or never if its instance ends first. Reports call an Outcome an answer, and a second instance a second copy, for readers who don't know Ganzir.
_Avoid_: late answer (a provider's answer to a Request that was already settled), delayed Message, timeout

**Place**:
Where in a run a Fault can happen, such as right after a Command was carried out.
_Avoid_: point (which is a choice point), position, moment

**Plan**:
What tells one run from the test's others: the order of Ganzir's own choices, and its Faults, each with its Place.
_Avoid_: scenario, schedule, seed (when meaning the whole Plan)

**Statement**:
What an author says with `assume(..)` about the outside world, or about what matters to the test: that something can't happen, is bounded, or makes no difference. It isn't the statement that opens a goal or a principle.
_Avoid_: assumption (which the risk budget has), filter, setting (when meaning a Statement)

**Coverage**:
What a passing test says that it tried, and what it left out. It isn't the Coverage of a mitigation, and doesn't count lines of code.
_Avoid_: code coverage, result, proof

**Driver step**:
One pass of the driver, in which it delivers at most one Message. `max_steps` limits these, and that is the step limit.
_Avoid_: step (in a report, or where a reader could take it for one), tick, iteration

**Step**:
One numbered line of a report, which tells one thing that happened in the run, so that a reader can follow and reproduce it. Many driver steps can go by between two Steps.
_Avoid_: driver step, event, action
