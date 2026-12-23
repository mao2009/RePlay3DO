# Round 28 progress

Start HEAD: `885833f` (`mao2009/r26-abcd-integration`).
Branch: `mao2009/r28-operator`.

## agent-evaluator-rs

- Remote `main` fetched: **`6d0e73d`** (PR #1 merged). The old local checkout
  was not trusted.
- Built in a separate worktree: `cargo build --release` passes;
  `agent-evaluator` CLI (`init`, `policy validate`, `event validate`,
  `evaluate`, `explain`, `next`, `gate`, `report`, `mcp`) is available.
- RePlay3DO policy: `agent-evaluation.toml`, validated.
  Digest: `sha256:0bf9b3d4022f903e8577ca87f1d233d6d02aa8bbdfa4c640387040685d11fc00`.
- No Agent session was scored in this round: the round ran in one Supervisor
  session and the only subagent (review) was not yet launched at the time of
  this record. An evaluation is not claimed where none ran.

## Operator dataflow (new evidence)

Method: `--write-trace 0x1fd570-0x1fd573` on the integrated build, capturing
every write to the field read at `0x328ec`.

| Step | Evidence |
|---|---|
| `0x1fd570` is written `0x20` at frame 219 by PC `0x31564` | memory-write event, value 0x20 |
| `0x31544: cmn r5,#1` / `0x31548: bne 0x31560` | r5 = 8 at the write, so the `bne` is taken |
| `0x31560: mov r0,#0x20` / `0x31564: str r0,[r8,#0x50]` | r8 = 0x1fd720 |
| The enclosing routine starts at `0x31438` (parameter r2 becomes r5) | disassembly |
| `0x328ec: ldr r1,[r1,#0x50]` reads 0x20 → `0x328f0 cmp r1,#0` → `0x328f8` → `0x32904: mov r1,#0x10` | r1 bit 4 set |
| `0x3281c: tst r1,#0x10` → `0x32824: blne 0x32384` → type byte 0 → `0x32440` stores `0xD13D1014` | failure |

This connects the error literal to a concrete field write for the first time.
It is **not** yet a root cause: the meaning of `r5` (signal/index 8), of
`[r8+0x50] = 0x20`, and why the dispatch item has type 0 are still unknown.
No forced register or error-code change was made.

## Other checks

- `origin/main` still has no common ancestor with the development history.
- No new game title-screen claim: Psychic Detective still stops before
  Operamath initialization.
