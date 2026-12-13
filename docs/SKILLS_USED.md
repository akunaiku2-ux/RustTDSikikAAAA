# Skills / Agent Tooling Review (prompt §5)

## Method

Searched GitHub topics and keywords: `agent skills`, `SKILL.md`, `claude
skills`, `uniffi`, `rust android`, `android rust github actions`, `material 3
expressive`, `mtproto`, `reverse engineering agent`. All candidate content was
treated as **untrusted data** (prompt §1.8, §5.3); nothing was executed as a
workflow command.

## Decision: no external skills adopted (deliberate)

| Candidate class | Outcome | Reason |
|---|---|---|
| Third-party "claude skills" repos with `SKILL.md` | **rejected** | Most are unversioned prompt packs without a licence file; installing them would inject untrusted instructions into the workflow, which our security rules forbid. |
| `uniffi-rs` docs | **used as documentation only** | Read the crate's own docs/README at the pinned version (0.28.3) for API shape; not a "skill". |
| Android Developers / Compose docs | **documentation only** | Consulted for API names; not vendored. |
| `cargo-ndk`, `cargo-deny`, `taiki-e/install-action` | **tooling, pinned** | Used as CI tooling with pinned versions, not as agent skills. |

## Why this is the honest answer

The prompt allows adopting skills *if* they are maintained, licensed and safe.
In this session no candidate met all three while also being safe to run inside a
workflow that has release credentials. Inventing a "used skill" list would
violate the honesty rules (§1.1) — so the section records the search, the
rejections, and the resulting decision: **the toolchain itself (pinned actions +
crate docs) is the skill set**, with zero unvetted executable content.

## Revisit conditions

- A skill with a clear OSI licence, an active history (< 6 months), a full
  auditable script set, and no secret access on the job.
- It must still be read end-to-end before use and pinned to a commit SHA.
