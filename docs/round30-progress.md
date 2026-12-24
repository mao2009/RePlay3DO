# Round 30 progress

Start HEAD: `a25d7f5` (`mao2009/r26-abcd-integration`).
Branch: `mao2009/r30-operator`.

## Evaluation

- `agent-evaluator-rs` used HEAD: `6d0e73d` (unchanged).
- Policy `agent-evaluation.toml` unchanged this round (canonical digest
  `sha256:0bf9b3d4022f903e8577ca87f1d233d6d02aa8bbdfa4c640387040685d11fc00`).
- No evaluation session was run and no Agent was launched: this round ran in
  one Supervisor session. No score is claimed where nothing ran.

## Operator: system item table differs

`GetItem` (`0x19e40`) resolves an item number as:

1. `item & 0xFFF`, compared with the capacity at `[r9+0xb0]`;
2. `chunk = item >> 7`, `index = item & 0x7f`;
3. `entry = chunk_table[chunk] + index * 8`.

The chunk table pointer is the literal at `0x19de4`: **`0x26bc0`**.

| Item-table chunk | 5DO at frame 930 | RePlay3DO at frame 400/930 |
|---|---|---|
| 0 | `0x1ffc00` (next `0x1eb9a0`) | `0x1ffc00` (next `0`) |
| 1 | `0x1e6be0` (next `0x1e3db0`) | absent (`0`) |
| 2 | `0x1e1350` (next `0x1d7c30`) | absent (`0`) |

RePlay3DO has allocated only the first 128-item chunk; 5DO has three chunks
(384 items). Item 8, used by the failing path, is inside chunk 0, so this
alone does not explain the failure, but it shows that RePlay3DO's system item
table stops growing much earlier than the reference.

This is measured state, not a root cause. No product code was changed for it.

## Status

- Operator root cause: not established.
- First causal divergence: not identified.
- Title screen: not reached.

CR29 items are unchanged from the round-29 report: CR29-01/02/03/04/05/06/07
OPEN, CR29-08 PARTIAL (module misregistration identified, not fixed),
CR29-09 PARTIAL (v6), CR29-10 PARTIAL, CR29-11 NOT_REACHED, CR29-12 NOT_RUN at
this HEAD, CR29-13 OPEN, CR29-14 DEFERRED, CR29-15 OPEN.
