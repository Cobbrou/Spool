# ADR-0013 — The FPS budget applies to the reference setup

- **Status**: Accepted
- **Date**: 2026-12-14

## Context

The phase 1 exit criterion asks for an FPS impact under 2 % with every frame of a 60 fps clip captured ([performance.md](../performance.md#1-budgets)). On the phase 0 laptop the display is driven by the integrated GPU and the game renders on the dedicated one, a common hybrid setup without a MUX switch. There, [`tools/bench-game`](../../tools/bench-game/README.md#findings) measures 7–8 % for a CPU-bound game at the 72 frames/s a 60 fps clip needs on a 144 Hz display. Spool's own work does not cause it: the cost is the same with or without encoding, and with our device on either GPU. What causes it is the work Windows does for each captured frame. That work contends with the game for the uncore (L3, ring, memory controller) the CPU shares with the integrated GPU. The only lever Spool has there is the captured frame rate, already as low as a 60 fps clip allows.

## Options considered

1. One < 2 % budget on every setup: cannot be met on such laptops, so it would block `v0.1` on something outside Spool's control.
2. A separate, looser budget for hybrid laptops with an integrated-GPU display: a second set of numbers to maintain for a setup where Spool can change nothing.
3. Budgets for the reference setup only, and the hybrid cost documented: users learn what to expect and how to avoid it.

## Decision

Option 3. The budgets in [performance.md](../performance.md#1-budgets), the < 2 % FPS impact included, apply to the reference setup: a display plugged into the GPU that renders the game. On hybrid laptops whose display runs on the integrated GPU, the cost is documented and the user guide recommends the dedicated-GPU (MUX) mode where the laptop has one.

## Consequences

- The phase 1 exit criterion is measured on a desktop, or on a laptop in dedicated-GPU mode, with `tools/bench-game` or PresentMon.
- Hybrid laptops are still measured, to catch regressions there, but their figures do not block a release.
- The user guide has to explain the hybrid cost and the MUX mode.
- If the reference setup misses the budget too, the cause is not hybrid graphics, and this ADR does not excuse it.
