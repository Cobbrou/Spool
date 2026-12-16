# ADR-0025 — UI design system: Tailwind v4, OKLCH tokens, encapsulated primitives and automated lint contracts

- **Status**: Accepted
- **Date**: 2026-12-16

## Context

`apps/spool-app` was initially built on Svelte 5 with hand-written scoped CSS and a minimal set of hex variables in `theme.css` ([ADR-0009](./0009-technology-stack.md)). As the desktop app grew to 16 views and modals (library, inspector, player with timeline/trims/exports, multi-section settings, cloud storage backends, first-run wizard, update modal), styling drifted across components: duplicated button/input/pill rules, inconsistent border radii, hardcoded pixel spacing, and static interactions with no spatial continuity.

We want to keep **Svelte 5 + Tauri 2 + Vite** for minimal bundle size, native responsiveness, and zero React runtime overhead, while adopting the engineering discipline of modern design systems:

- **shadcn/ui** component architecture: encapsulated, variant-driven primitives (`src/components/ui/`) built on Tailwind CSS v4 semantic tokens rather than ad-hoc per-view CSS.
- **Fluid Functionalism** motion philosophy: motion conveys state changes and spatial continuity (sliding proximity hover and active indicators, tactile press feedback, purposeful enter/exit curves) rather than decoration.
- **Craft-first UI engineering** (OKLCH color space, concentric border radii, optical alignment, tabular typography, WCAG 2.2 AA accessibility).
- **Automated contract enforcement** (`@shadcn/lint` via ESLint with `svelte-eslint-parser`, plus `oxlint` / `systomic` on TypeScript modules) so neither humans nor AI assistants can introduce raw colors, arbitrary values, inline styles, or restyling drift.

## Decision

1. **Keep Svelte 5 + Tauri 2 + TypeScript + Vite** as the frontend runtime (no migration to React).
2. **Adopt Tailwind CSS v4** (`tailwindcss` + `@tailwindcss/vite`) with `clsx`, `tailwind-merge`, and `tailwind-variants` for variant-driven styling.
3. **Define all colors in OKLCH** inside `src/styles/theme.css` (`:root` dark theme and `:root[data-theme="light"]`) and expose them exclusively through Tailwind v4 `@theme inline` semantic tokens (`bg-canvas`, `bg-surface`, `bg-elevated`, `text-foreground`, `text-muted-foreground`, `bg-accent`, `text-accent-foreground`, `border-subtle`, `border-strong`, `status-live`, `status-danger`, etc.).
4. **Encapsulate reusable UI primitives in `src/components/ui/`** (`Button`, `Badge`, `Input`, `Card`, `Switch`, `Kbd`, `Tabs`, `Separator`, `Dialog`, `SectionHeader`, `SlidingIndicator`, etc.) plus accessible composite controls (`Dropdown`, `ContextMenu`, `TagInput`, `Toast`). Feature views compose these primitives and only pass layout classes (`flex`, `grid`, `gap-*`, `w-*`, `min-w-0`), never restyling internals.
5. **Enforce design-system contracts in `pnpm lint`**:
   - ESLint with `svelte-eslint-parser` + `@typescript-eslint/parser` + `@shadcn/lint` (`no-raw-colors`, `no-arbitrary-values`, `no-inline-styles`, `no-unknown-classes`, `no-restyle` outside `src/components/ui/`).
   - Oxlint with `systomic` on TypeScript modules (`src/**/*.ts`).
   - All motion respects `prefers-reduced-motion: reduce` and stays within crisp utility durations (`<= 240ms`).

## Consequences

- Updates the UI styling row of [ADR-0009](./0009-technology-stack.md) from "scoped Svelte styles with CSS variables (no CSS framework)" to "Tailwind CSS v4 with OKLCH semantic tokens, encapsulated `src/components/ui/` primitives, and `@shadcn/lint` + `systomic` lint contracts".
- `pnpm lint` joins `pnpm test` and `pnpm build` as a required check for `apps/spool-app`.
- Every existing Tauri IPC command, Fluent translation key, keyboard shortcut, and Vitest suite remains unchanged.
