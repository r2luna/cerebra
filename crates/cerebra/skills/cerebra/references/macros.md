# Cerebra macro reference

Extracted from `crates/cerebra-macros/src/{action,procedure,query,payload,schema,options}.rs`.
Options are comma-separated. A *flag* is a bare name (`queued`), never `queued = true`. Every
option may appear at most once (`` `x` is given twice ``). A string value must be a non-empty
string literal. Span values (`10.minutes()`) are evaluated with `laravel::time::ToSpan` in
scope, so no import is needed inside the attribute.

## `#[cerebra::action(..)]`

Goes on an `async fn` whose first parameter is the payload (`&mut P` or `&P`) and whose other
parameters are `Inject<T>` services. Return `()`, `Flow`, `Result<(), E>` or `Result<Flow, E>`
(`E: Into<laravel::Error>`). No generic parameters or `where` clause unless `payloads` is set.

| Option | Value | Default | Constraints | Example |
| --- | --- | --- | --- | --- |
| `run_if` | `fn(&P) -> bool` (path or closure) | always runs | Pure: re-evaluated on durable replays. Also checked by `run` and `dispatch` | `run_if = is_paid` |
| `queued` | flag | not queued | Payload must be `&P`, and `Serialize + Deserialize` | `queued` |
| `queue` | string | procedure's `queue`, else connection default | needs `queued` | `queue = "emails"` |
| `connection` | string | default connection | needs `queued`; applied at every dispatch | `connection = "redis"` |
| `name` | string | job path `<module>::<action>::Job` | needs `queued`; the job name. With `payloads`, each job is `"<name><Payload>"` | `name = "mail.welcome"` |
| `delay` | span, `Timestamp` or `ZonedDateTime` | none | needs `queued`; in a durable procedure, a sleep before the step | `delay = 10.minutes()` |
| `tries` | integer literal >= 1 | Laravel's | queued job and durable step | `tries = 3` |
| `backoff` | span, or `[span, ..]` | Laravel's | queued job and durable step | `backoff = [10.seconds(), 1.minutes()]` |
| `timeout` | span | Laravel's | queued job and durable step | `timeout = 30.seconds()` |
| `max_errors` | integer literal >= 1 | Laravel's | needs `queued` (Laravel's `max_exceptions`) | `max_errors = 2` |
| `retry_for` | span | none | needs `queued` (Brain's `retryUntil`) | `retry_for = 1.hours()` |
| `debounce_for` | span | not debounced | needs `queued`; a `delay` replaces the wait | `debounce_for = 30.seconds()` |
| `max_wait` | span | none | needs `queued` and `debounce_for` | `max_wait = 5.minutes()` |
| `debounce_id` | `Fn(&P) -> impl ToString` | `""` (one group) | needs `queued` and `debounce_for`; only its HMAC digest is stored; a masked (`[redacted]`) ID is refused | `debounce_id = \|p: &Reindex\| p.product_id` |
| `failed` | path to `async fn(&P, &cerebra::JobFailure)` | none | needs `queued`; called once the job fails for good | `failed = notify_ops` |
| `payloads` | `[Path, ..]` (non-empty array of type paths) | one concrete payload | The payload parameter is `&mut impl Trait` / `&impl Trait` (or a generic); expanded once per type | `payloads = [Checkout, Renewal]` |

`tries`, `backoff` and `timeout` don't need `queued`: on a plain action they configure its
step in a durable procedure and are ignored by a sync run.

Generated (companion module `<action>`): `NAME` (module path), `step()`, `run(&mut p)`; with
`queued` also `dispatch(p) -> Result<Option<JobId>>` (`None` when `run_if` skipped it),
`dispatch_with(p, |d| d.on_connection(..).on_queue(..).delay(..))` and the job `Job`
(`<Payload>Job` per payload with `payloads`).

## `#[cerebra::procedure(..)]`

Goes on a non-generic struct that implements `cerebra::Procedure` (`type Payload`,
`fn steps() -> Steps<Payload>`).

| Option | Value | Default | Constraints | Example |
| --- | --- | --- | --- | --- |
| `name` | string | `module_path::Struct` | Required with `durable`; also the queued job's and the workflow's name. Keep stable | `name = "users.register"` |
| `queue` | string | none | Fallback queue of its queued actions; queue of its job (`queued`) or workflow (`durable`) | `queue = "billing"` |
| `queued` | flag | off | Not with `durable`; payload `Serialize + Deserialize` | `queued` |
| `durable` | flag | off | Needs `name`; not with `queued`; payload `Serialize + Deserialize` | `durable, name = "users.onboard"` |

Generated: `NAME`, `run(p) -> Result<P>`, `step()`; with `queued`, `<Name>Job` and
`dispatch(p) -> Result<JobId>`; with `durable`, `<Name>Workflow { payload: Stored<P> }`,
`start(p) -> Result<RunId>` and `start_with(p, |start| start.unique(..))`.

## `#[cerebra::query]`

Takes no options. Goes on a free function (no `self`); the function is unchanged and listed
in `cerebra:show`.

## `steps![..]`

`steps![a, b.run_if(|p| p.paid), path::to::NestedProcedure]`. Each entry is a path to a
`#[cerebra::action]` function or a `#[cerebra::procedure]` struct, optionally followed by
`.run_if(fn(&P) -> bool)`. Expands to `vec![a::step(), ..]`. All entries take the procedure's
payload type. Trailing comma allowed.

## `#[derive(cerebra::Payload)]`

Needs `serde::Serialize` and `laravel::validation::Validate` (or `#[laravel::input]`), unless
`#[payload(no_validate)]`. Works on structs (named or tuple) and enums; not unions.

| Attribute | Where | Value | Constraints | Example |
| --- | --- | --- | --- | --- |
| `#[payload(no_validate)]` | struct/enum | flag | The only container option; drops the `Validate` requirement | `#[payload(no_validate)]` |
| `#[sensitive]` | field | none | No arguments; the type must implement `cerebra::Redacted` (`SensitiveString`, `Sensitive<T>`, `Option`/`Vec`/`Box` of them) | `#[sensitive] pub pin: Sensitive<u32>` |
| `#[payload(model = M)]` | named struct field | model path | `cerebra:run` searches `M`'s table; not on a sensitive field | `#[payload(model = User)] pub user_id: i64` |
| `#[payload(get = Trait)]` | named struct field | trait path | Implements `fn <field>(&self) -> &T`; repeatable; not on enum fields | `#[payload(get = HasCard)]` |
| `#[payload(get_mut = Trait)]` | named struct field | trait path | Implements `fn <field>_mut(&mut self) -> &mut T`; not on enum fields | `#[payload(get_mut = HasCard)]` |

Fields typed `SensitiveString` or `Sensitive<..>` (also inside `Option`, `Vec`, `Box`) are
sensitive without `#[sensitive]`; the check is syntactic, so mark a renamed import explicitly.
Nested structs that derive `Payload` contribute their own secrets.

## Compile-time errors by macro

| Macro | Message |
| --- | --- |
| action | `an action is an \`async fn\`` |
| action | `an action takes its payload first, as \`payload: &mut Payload\` or \`payload: &Payload\`` |
| action | `an action generic over its payload lists the payload types it serves, as in \`#[cerebra::action(payloads = [Checkout, Renewal])]\` ...` |
| action | `\`payloads\` lists the payload types, such as \`payloads = [Checkout, Renewal]\`` |
| action | `a queued action takes its payload as \`&Payload\`: it runs later, in a worker, on its own copy` |
| action | `` `<key>` is an option of queued actions: add `queued` `` |
| action | `` `max_wait` limits how long a debounced dispatch waits: add `debounce_for` `` |
| action | `` `debounce_id` tells a debounced action's dispatches apart: add `debounce_for` `` |
| action | `` `<key>` is a whole number of at least 1, such as `<key> = 3` `` (`tries`, `max_errors`, queued) |
| action | `give this parameter a plain name` |
| action (type check) | `an action can't return \`T\`` / `an action can't take \`T\` as a parameter` |
| all | `unknown \`#[cerebra::<macro>]\` option: expected ...` / `` `<key>` is given twice `` |
| all | `expected a non-empty string, such as \`name = "users.register"\`` |
| procedure | `` `#[cerebra::procedure]` goes on a struct, such as `pub struct RegisterUserProcedure;` `` |
| procedure | `a procedure can't be generic: it has one concrete payload type (ADR 0001)` |
| procedure | `a durable procedure needs a stable name, such as \`#[cerebra::procedure(durable, name = "users.register")]\` ...` |
| procedure | `a procedure is \`durable\` or \`queued\`, not both: a durable run already advances in queue workers` |
| procedure (type check) | `` `X` is missing `#[cerebra::procedure]` `` |
| query | `` `#[cerebra::query]` takes no options `` / `a query is a free function, without \`self\`` |
| Payload | `a payload can't be a union` / `` `#[sensitive]` takes no arguments `` |
| Payload | `unknown \`#[payload]\` option: expected \`no_validate\`` |
| Payload | `unknown \`#[payload]\` field option: expected \`model = Model\`, \`get = Trait\` or \`get_mut = Trait\`` |
| Payload | `` `get` and `get_mut` are for struct fields: an enum's fields exist only in their variant `` |
| Payload | `` `get` and `get_mut` name their method after the field: give the field a name `` |
| Payload | `a sensitive field can't use the model picker: ...` |
| Payload (type check) | ``a `#[sensitive]` field of type `T` would show its value`` |
