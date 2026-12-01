# {{intake_id}} — Solution

<!-- Flow, components, data, interfaces and design decisions (workflow §5.4).
     Aim for 800 words above "## Detail". Refer to REQ IDs and situation
     numbers; do not retell them. -->

## Summary

<!-- At most 150 words: the approach in two or three sentences, the
     decisions the user is asked to bind, and what changed since the last
     revision. -->

## Flow

<!-- One diagram, one question (who calls whom — or — which states exist),
     as a ```mermaid block: about eight nodes, a verb on every arrow. A
     second question gets a second diagram. Never draw in text.

     ```mermaid
     sequenceDiagram
       User->>CLI: filter --status done
       CLI->>Store: list(status)
       Store->>CLI: tasks
     ``` -->

## Data model

<!-- When the change touches stored data: every table it adds or changes as
     a ```mermaid erDiagram — columns with types, keys (PK, FK, UK) and the
     relations between tables — then the migration in one line each (new
     column default, backfill, index). Delete this section when no stored
     data changes.

     ```mermaid
     erDiagram
       TASK ||--o{ TASK_TAG : has
       TASK {
         bigint id PK
         varchar status "open|done"
       }
       TASK_TAG {
         bigint task_id FK
         varchar tag
       }
     ``` -->

## Reuse

<!-- Before deciding: what the project already has of the same kind. One row
     for each table, endpoint, flow or component this change adds — the
     existing code that does nearly the same (path), and whether the new
     thing calls it, extends it, joins it into one shared piece, or stays
     separate and why. What differs between cases should be data (a config
     field, a column, a flag), so the next case needs no new code. A row the
     implementation may not change becomes a binding decision below. Delete
     this section when the change adds nothing new.

     | New | Similar existing | Decision |
     |-----|------------------|----------|
     | Status filter on `list` | tag filter, `src/list.rs` | extend the filter struct with `status`; no second query path | -->

## Skeleton

<!-- The structure the code will have, for the user to decide before any
     code exists: each production file added or changed with its one
     responsibility, the public signatures, and the core flow as numbered
     comment steps — no bodies. It binds like a decision: a production file,
     a public signature or a step order it does not have needs an amendment;
     private helpers, local names and tests are the implementing agent's.
     Write "None: no new file or public signature." when the change adds
     none.

     | File | Responsibility |
     |------|----------------|
     | `src/list.rs` | Parse `--status`, call the store, print |
     | `src/store.rs` | Filter by status; no printing |

     ```rust
     // src/store.rs
     pub fn list(&self, filter: &Filter) -> Result<Vec<Task>>
     // 1. Reject an unknown status (D-1)
     // 2. Read tasks
     // 3. Keep those matching every field of `filter`
     ``` -->

## Binding decisions

<!-- What implementation may not change without an amendment. One row each.

     | # | Decision | Why | Rejected alternative |
     |---|----------|-----|----------------------|
     | D-1 | Status is an enum, not free text | REQ-001: unknown is an error | free text + validation at read | -->

## Implementation suggestions

<!-- What the implementing agent may do differently. Short bullets. -->

## Open questions

## Detail

<!-- Optional. Components and interfaces (paths, signatures, formats),
     assumptions and the evidence they hold. For the implementing agent. -->
