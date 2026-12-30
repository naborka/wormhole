# Code

The repository's own stack, conventions and gates win over anything here.

## Requirements people miss

- Flow: who acts, what state changes, what must still be true afterwards. Then refused, repeated, half finished, out of order, two at once.
- Stored data: what happens to the rows, indexes and code that exist today, and what is the way back?
- Screen: fewest steps for the main task. The user sees, where they are looking, what happened, what failed and how to undo it. Empty, slow, long text, keyboard, phone.

## Design

- Trace the real path from entry point to effect, with its callers and tests. Code and output are evidence; names, comments and docs are claims.
- One owner for each fact and rule. Search for the existing one before writing another.
- Make wrong states impossible with types, constraints and transactions. Validate at the boundary, trust inside.
- A class, interface or abstraction does one job you can say in a sentence, and has a second user today. Otherwise a function will do.
- A name is the word the business uses, for the same thing everywhere, and shows the unit, state or direction.
- Change a contract (API, schema, event, stored data) in steps: add the new, move every caller, remove the old. Old and new run side by side during a rollout.
- A remote call can fail, hang or run twice. Give it a timeout, a bounded retry and an idempotent effect.
- Bound what grows: queries per item, result sets, queues, caches. Optimise further only what you measured.

## Build

- New behaviour starts with a test you have seen fail for the expected reason.
- A bug: reproduce it, fix the cause where it lives, then search for the same mistake elsewhere. Only the symptom is fixable: say so and name the cause.
- Tests assert outcomes the user cares about, the unhappy path included. Build the general behaviour, not the inputs the test happens to use. Existing checks stay as strict as you found them; when one looks wrong, show why and let the user decide.
- An error reaches someone who can act on it, with context.
- Take a library's API from its installed version. Before adding a package, confirm it exists, is the one you mean and is maintained.
- Comments explain why.

## Secure

Follow every value an outsider controls to the place it is used.

- Access: the server checks that this caller may touch this object, on every path, and denies by default.
- Injection: bound parameters for queries, argument lists for commands, escaping for output, resolved paths kept inside their root, an allowlist for outgoing URLs.

## Prove

- Run the check for each requirement, then the repository's gates. Use the changed thing for real when it can run here.
- Risky change: a fresh subagent gets the request and the diff, and reports only wrong behaviour, security holes and missed cases. Confirm each finding in the code before acting on it.
- Nothing is in the diff for a reason outside the request.
