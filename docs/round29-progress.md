# Round 29 progress

Start HEAD: `7d67472` (`mao2009/r26-abcd-integration`).
Branch: `mao2009/r29-operator`.

## Evaluation basis

- `agent-evaluator-rs` remote `main`: `6d0e73d` (unchanged this round).
- Built CLI used from `/home/loach/work/agent-evaluator-r28/target/release/agent-evaluator`.
- RePlay3DO policy `agent-evaluation.toml` was **not modified** this round:
  file sha256 `d3becd6c1b7cd769…`, engine-canonical policy digest
  `sha256:0bf9b3d4022f903e8577ca87f1d233d6d02aa8bbdfa4c640387040685d11fc00`.
- No Agent session was scored this round: the round ran in one Supervisor
  session with no subagent. No evaluation point is claimed where none ran.

## Operator: item-management context (new evidence)

Continuing the round-28 write chain (`[0x1fd570] = 0x20` by PC `0x31564`):

| Finding | Evidence |
|---|---|
| The routine containing `0x31438` is item/port setup called from `0x19e40` | `0x19fa8: bl 0x19e40` → `0x19e40` is `GetItem` |
| `GetItem` identity | string at `0x19f10`: `GetItem: unable to extend system item table` |
| `r5` is the item-table index/handle passed as `r2` into `0x31438` | `0x31450: mov r6,r1` / `0x31454: mov r5,r2` |
| When `r5 != -1`, the code writes `0x10` into the per-item byte at `r4+r5+0xd0` (or `+0xf0`) and sets `[item+0x50] = 0x20` | `0x31514..0x31564` |
| When `r5 == -1`, `[item+0x50] = 0` | `0x3154c..0x31554` |
| `0x328ec` reads that field; `0x20 > 0` leads to `r1 = 0x10` and the `0x32384` dispatch | disassembly |

So the error literal is reached through a valid item handle (`r5 = 8`), not
through obviously corrupt data. The meaning of the `0x20` field and the type-0
dispatch object remain unknown. This is a chain segment, not a root cause, and
no product code was changed for it.

## Not done

- No product-code fix for the Operator stop.
- No independent review at this HEAD.
- CR27 items are unchanged from the round-28 report except CR27-15 (evaluator
  already adopted).

## Quality

`cargo test --workspace` at this HEAD: 544 passed, 0 failed (round-28 final
HEAD `7d67472`; only a documentation file is added after it in this round).
