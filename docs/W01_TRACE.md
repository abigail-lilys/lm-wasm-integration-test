# W01 — Deterministic VM Trace and Input Replay

## Scope

W01 adds an opt-in VM-step trace and records host inputs alongside VM execution. The trace is diagnostic: it observes the current host adapter as-is and does not redefine page/PC-specific behavior as engine semantics.

`frame` means the monotonic VM `step()` sequence number. It is **not** a browser/rendered frame number.

## API

After `start_session()`:

```rust
vm.set_trace_enabled(true)?;
// Run the game and submit host inputs through the normal LmVm APIs.
let trace = vm.take_trace_jsonl()?;
```

The trace can be drained repeatedly. `take_trace_jsonl()` returns all rows since the previous drain; `set_trace_enabled(false)` flushes pending VM rows before disabling capture.

## JSONL rows

`kind: "step"` rows include:

- monotonic VM step sequence and virtual `time_ms`;
- executing page/PC and resulting page/PC;
- total executed instruction count and call-stack depth;
- current pending type, deadline, StopEvent and Calc-recheck flag;
- suspended Wait metadata when a Timer callback temporarily takes over;
- queued Timer events (sender and auto-scrap);
- object count + stable FNV-1a64 object-state digest;
- stable FNV-1a64 variable-state digest;
- `ProjectStepOutcome` debug representation.

`kind: "input"` rows include the VM-step sequence and virtual time at which the host input was accepted. Covered APIs include virtual time advancement, keyboard state / one-shot push, dialogue advance, menu selection, text submission, button clicks, menu cancellation, page invocation, slider changes, Timer servicing/enabling, object removal, display/image-size configuration, host date/time, frame-yield changes, debug variable injection, and completion of host save-screen/file-dialog requests. VM step rows are flushed before each accepted host input, preserving their JSONL causal order.

The digests are deterministic comparison aids, not cryptographic integrity hashes. Variable names/values and complete object properties are intentionally not copied into each row; hashes keep the trace bounded and avoid leaking game text into routine logs.

## Input trajectory fixture

`tests/fixtures/w01-real-game-input.jsonl` is a status-gated scenario for a real-game regression. Its page/choice strings are test data only. It covers menu selection, dialogue clicks, input submission, virtual-time advancement, and a keyboard press through the generic `set_key_state()` API. It deliberately does not use `queue_key()`, whose current implementation contains map-loop PC-specific semantics and is tracked in `WASM_API_HOST_SPECIAL_CASE_AUDIT.md`.

The test runs the same fixture twice and asserts byte-for-byte equality of the combined JSONL. `kind: "input"` rows are the timestamped record of the actual accepted host inputs; `advance_time` entries preserve their requested delta as well as the resulting absolute virtual time.

## Known limits

- Coordinate mouse move/down/up and VM-side hit-testing are not present yet; semantic `advance()` / `click_button()` actions are recorded instead. Mouse hit-testing belongs to W-05.
- The runtime currently has only `timer_fire_queue`; W-05 will widen this to a unified event queue.
- `suspended_wait` and `suspended_flip` callback states are included in their own trace fields. Event callbacks accepted by the host are recorded as input rows before the callback's VM steps.
- The fixture is status-gated rather than a free-running wall-clock schedule. Its generated input rows carry the actual VM-step sequence and virtual timestamp, so comparisons remain deterministic.
- Capture is opt-in. Object/variable digests are calculated per VM step only while tracing is enabled.
- The current execution environment does not have `cargo` or `rustc`; `cargo test --release` and this test have not been compiled or executed here. Run in the target Termux project:

```sh
cd ~/lm-wasm-integration-test
cargo test --release --test w01_trace_replay -- --nocapture
cargo test --release
```
