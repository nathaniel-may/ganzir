# verification/

Verus proves the kernel's promises on its production code ([kernel-verification](../docs/design-basis/architecture/kernel-verification.md)). Read the linked verification contract first. This directory holds the spec and the proofs. `crates/ganzir` holds only short gated contracts that name spec functions here.

## Layout

- `spec/` is the **claim**: what the proofs promise and what they assume. `spec/obligations.toml` lists every trusted item with what it assumes, and the trusted base. `spec/entry_points.rs` calls each pinned kernel function (including `new`, `start`, `request_shutdown`, `step`, `advance`, `deliver`, `route`, `request_target`, `enqueue_fact`, `absorb`, `settle`, `exit_with` and `apply_holds`) with only its approved precondition and requires its approved results, so Verus fails if a contract is narrowed. `spec/tests.rs` holds spec tests, each named `rejects_*` or `admits_*`, that pin what the spec rejects and admits. `spec/confirmation.rs` holds the promise for confirmed Facts' tracking, and `spec/confirmation_tests.rs` its spec tests. `spec/canaries.rs` holds the canaries, whose names `check-canary.sh` pins.
- `proof/mod.rs` holds checked helper contracts, loop-invariant predicates and lemmas. It can change without code-owner review.
- The rest of this directory, including the type proxies and the trusted declaration module, has a named code owner. The branch ruleset controls approval enforcement.
- `driver.rs` is the root, included from `crates/ganzir/src/driver.rs` through a gated `#[path]` module, so specs can read `Driver`'s private fields.
- `verus-version` pins the Verus release and the matching `vstd`. `install-verus.sh` installs them, for CI and for you.

## Run it

From the repository root. These are the `Verus` CI job's commands, in order:

```sh
rustup toolchain install                     # the toolchain pinned in rust-toolchain.toml
eval "$(verification/install-verus.sh)"      # verus, cargo-verus and z3 on PATH (cached in ~/.cache/verus)
python3 -I verification/check-obligations.py # the trusted allowlist and the trusted base
cargo verus verify -p ganzir --features verus --fwd-verus-args-to roots \
  --config 'build.rustflags=["--cap-lints","warn"]' -- --no-cheating
verification/check-canary.sh                 # every canary fails: the assumptions do not prove false
verification/check-note.sh                   # a known-bad edit fails with its proof note
```

Mutation testing is slower and runs on demand (the `Verus mutants` workflow, or a PR labeled `verus-mutants`): `cargo install cargo-mutants --locked --version 27.1.0`, then `python3 -I verification/mutants.py --jobs 4`. It lists every mutant of `driver.rs` that Verus still accepts; classify each in [`mutants.md`](mutants.md).

While iterating, `cargo verus focus` with the same arguments skips re-verifying `vstd`. After `--`, `--expand-errors` shows which part of a clause failed, `--time` shows timing, and `--output-json` gives machine-readable results, with each failure's `proof_note` under `failed_proof_notes`.

`--cap-lints warn` is there because Verus's specs for standard-library functions expand to `unsafe` declarations, which the workspace's `forbid(unsafe_code)` would reject. It applies only to this job. The Quality gate keeps the lint.

## When a proof fails

A failure names the clause, and its `proof_note` names the promise, such as "Lifecycle: …". Work through these in order:

1. **Decide whether the change broke the promise or only the proof.** Read the promise in `spec/`. If the kernel now does something the promise forbids, the kernel change is wrong, or the promise must change. If a promise needs to change, say so in the PR body and stop there for the maintainers' decision.
2. **If only the proof broke, fix it in `proof/` or in the annotation.** Usual causes: a loop invariant that no longer restates what the body needs, a helper contract that no longer says what the entry point relies on, or a new helper with no contract. Give it `verus_verify` and a contract, because unannotated functions are invisible to Verus.
3. **Done means all five checks pass:** the manifest check, `cargo verus verify` with `--no-cheating`, the canary, the note check, and the Quality gate.

The one escape hatch is to mark a function trusted (`external_body`). That changes `spec/obligations.toml`, so it needs the maintainers' approval. Ask for it in the PR body, with the reason and what the contract assumes.

## Writing a promise

A green run proves only what the spec says, and a careless spec is satisfied by a kernel that does nothing. Before a promise in `spec/` is done, check each of these:

1. **Both directions.** A gate needs its *only if* ("Starting ends only when the gate holds") and its *if* ("when the gate holds, `step` leaves Starting"). With only the first, a kernel that never moves satisfies the spec.
2. **What the caller sees.** Tie each returned value (`Progress`, `ExitReason`, `wake_at`) to the stored state. A runtime acts on what `step` returns, not on the driver's fields.
3. **Every entry point, and the initial state.** A property of a field holds from `Driver::new` and across every public call, not only across `step`.
4. **Provenance.** A record ties to the event that set it, by naming it, as the shutdown record names the `ShutdownRequested` it came from.
5. **Every write the promise depends on.** If a promise reads a map, specify how each operation changes the map. Otherwise deleting the write still verifies, because an empty map satisfies every gate.
6. **One canonical predicate.** A `Driver`-level spec function calls the canonical one in `spec/lifecycle.rs`; it never restates its clauses. Strengthening the canonical predicate must strengthen what the kernel has to prove.
7. **Tests in pairs.** An `admits_*` test shows the spec allows intended behavior; only a `rejects_*` test shows it rules something out. Every `admits_*` has a `rejects_*` partner.
8. **This call's inputs.** Tie each effect to the arguments of the call that has it, not just to a well-formed result. `apply_holds` was proved right for whatever operations it got, and `absorb` could still hand it none. Ask of every output: would it still verify if the code used an empty, stale or constant input instead?
9. **State that crosses calls.** A field that one call sets and a later call reads, such as when a phase began, is part of the promise. Say what each call leaves in it. A spec that recomputes the value from the current call agrees with code that forgets it, as a deadline restarting from every step's `now` did. The same goes for settings a call installs (pin them on the call that installs them, and keep them on every later call), and for a call documented to change nothing when it refuses: say `final == old`.
10. **Every path, or wait.** A promise lands when every path to it is checked. One with a known gap at a call site, or one a later tranche will replace, waits for that tranche. An exception in a progress clause is conditional on its cause: "or it delivers" must say what made a delivery possible, or a step that claims one passes.

## Choosing what to trust

- **Try to break an assumption before writing it.** Look for a way to violate it through the public API in safe Rust. If there is one, the assumption is false: make the mistake inexpressible in the types where you can (as `Handled` keeps safe code from getting a second `Out`), and have the kernel check it at run time with a `Miswired` variant, so the proof needs no assumption.
- **Put the trust boundary on code the kernel doesn't own,** such as the Ecosystem's `>=`, and verify the kernel's own code around it. A trusted kernel function's body can be wrong without any proof failing.
- **A canary per context.** A canary that only calls the assumptions catches an unconditional contradiction. An assumption used under a condition (a gated delivery, an ungated one) needs a canary in that context too. Call each assumption directly: a canary that calls a function whose contract uses an axiom sees only that contract, not a contradiction inside its body. Canaries live in `spec/canaries.rs`, and `check-canary.sh` names each one.
- **Back a claim about generated code with a test of the generator,** as `crates/ganzir/tests/lifecycle_messages.rs` backs C7 with a `messages!` enum.

## Judging whether the spec has teeth

Hand-picked mutants find the mistakes you thought of. After each tranche, run the mutation pass and classify every mutant Verus still accepts in [`mutants.md`](mutants.md): either the spec gains an obligation that rejects it, or `mutants.md` assigns it to the tranche that will, with the reason. Record the new score there. The score is a baseline to raise tranche by tranche, not a target.

Generated mutants change one operator or one return value. They miss semantic edits: passing an empty slice, not saving a value, returning a made-up result early. So each tranche also gets an adversarial review, by someone who did not write the spec, trying edits like those against items 8 to 10 of "Writing a promise".

## Writing annotations in `crates/`

- Gate everything: `#[cfg_attr(verus_only, verus_spec(...))]`, `#[cfg_attr(verus_only, verus_verify(...))]`, `#[cfg(verus_only)] use ...`. `cfg(verus_only)` guards `use` lines, attributes and the `#[path]` module only. Code that differs under Verus makes the proof say nothing about the code that runs, and the manifest check rejects any such site it doesn't list.
- A contract names spec functions, one line per clause. If a property needs more than a line, it becomes a named spec function: a promise goes in `spec/`, and a helper's postcondition goes in `proof/`.
- Give each new promise a `proof_note` naming the property and its design-basis citation, so its failure says what broke. Put it on the **ensures expression** (`#[verifier::proof_note("design-basis:<slug>: …")]` on the line before the clause): on the spec function's declaration it never reaches `failed_proof_notes`.
- When the prover forces a reshape of kernel code, write a comment saying which Verus limitation it works around, with the upstream issue where there is one.

## Pitfalls

Each of these has cost real time:

- **Version skew.** `vstd` must be exactly the crates.io version paired with the Verus release in `verus-version`. A mismatch fails every contract with "`#[verus::internal(...)]` attributes must not be used directly". Bump both together; the manifest check enforces it. Never depend on `vstd` through git, or every normal build clones the Verus repository.
- **`E0425 cannot find function`** on a `verus_spec` contract of an associated function without `self` means the enclosing `impl` lacks `verus_verify` ([verus-lang/verus#2384](https://github.com/verus-lang/verus/issues/2384)). Mark the impl.
- **Function pointer types are unsupported.** That's why `Driver`'s `PhantomData<fn() -> E>` is seen through the `EcoMarker` alias ([verus-lang/verus#3641](https://github.com/verus-lang/verus/issues/3641)). Remove the alias when that issue lands.
- **`View` is shadowed.** `crate::plugin::View` shadows `vstd`'s `View`, which `@` needs: `use vstd::view::View as _;`.
- **Visibility.** A spec function that reads private fields is `pub open(in crate::driver) spec fn`. A public contract can't construct `pub(crate)` enum variants, so wrap them in spec functions. A spec function named in a public trait's contract needs a public name.
- **`Structural`.** Exec `==` on a kernel enum needs `derive(vstd::prelude::Structural)` under `cfg_attr`.
- **Prelude.** `vstd::prelude::verus_verify` works by path on types, but on functions and impls it expands to a bare `verus_spec`, so any file with annotated functions needs `#[cfg(verus_only)] use vstd::prelude::*;`.
- **Loops forget.** Inside a loop, Verus knows only the invariant. Restate the preconditions the body needs. A read-only loop over `&mut self` with early returns needs `self == old(self)`.
- **Unsupported syntax:** `for` over a generic `impl IntoIterator` (use `while let` with the clippy `expect`), let-chains in conditions, and reading trait constants such as `S::EXPLORES` (read them behind a trusted helper; [verus-lang/verus#2658](https://github.com/verus-lang/verus/issues/2658)).
- **Quantifier triggers.** A quantifier over a ghost struct's field doesn't trigger through `Lc { .. }.field`. State quantified predicates over plain fields.
- **`--no-cheating` and `vstd`.** Without `--fwd-verus-args-to roots`, the flag also reaches `vstd` and fails with "`--is-vstd` is not allowed with `--no-cheating`".
- **Trusted closure.** Under `--no-cheating`, everything trusted code names must itself be trusted. When an item enters or leaves the trusted base, update `[trusted_scope]` in `spec/obligations.toml`.
  - Type proxies assume nothing. Keep them in the untrusted `proof/types.rs`, or they pull every kernel type into the trusted base.
  - Verified code inside a trusted file needs `#[cfg_attr(verus_only, verus::untrusted)]`, and so does trusted code that calls it.
- **Where an assumption lives.** An external trait spec or `assume_specification` that carries `ensures` belongs in `spec/assumptions.rs`; the manifest check enforces this. One without a contract belongs in `trusted_decls.rs`.
- **Closures hide results.** Verus can't see what a closure passed as an argument returns, and a contract on such a closure doesn't parse. Write a `match` instead of `Option::map(|x| …)` when the result matters to a proof.
- **Uninterpreted spec functions over a trait spec's `Self`** need a `?Sized` type parameter.
- **Compare `VecDeque`s by view**, as in `flows@[i]@`. Equality of the values themselves won't follow from frame conditions.
- **Early returns.** An `ensures` about a field fails on an `Err` returned before the field is written. Make it conditional on `Ok`.
- **"Only grew" frames.** When chaining them, put the quantifier's trigger on the `old` side.
- **Clippy against Verus.** `collapsible_if` pushes toward let-chains, which Verus rejects. Write a `match` with a guard instead.
- **`cargo fmt` follows `#[path]`.** Files here must be fmt-clean. `verus!{}` bodies are left alone.
- **`BTreeMap` needs concrete equality.** Exact `insert`/`remove` results need `obeys_cmp_concrete_eq` for the key type as well as `obeys_cmp` (both are C2).
- **Recursive spec functions in spec tests** unfold one level by default; a test over a short sequence needs `reveal_with_fuel(f, n)`.
- **A `Vec`'s length has no upper bound in vstd.** `Driver::new` requires fewer than `usize::MAX` Decls so the kernel's flow fits after them.
- **Hand the solver fields, not closures:** `Option::map_or`, `and_then` over `&mut` and `iter().all` lose what Verus needs; the kernel uses `match` or a small verified loop instead, with a comment.
