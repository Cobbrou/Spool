<script lang="ts">
  import type { Snippet } from 'svelte';
  import { tv, type VariantProps } from 'tailwind-variants';
  import { cn } from '../../lib/cn';

  const badgeVariants = tv({
    base: 'inline-flex items-center gap-1 rounded-sm border px-1.5 py-0.5 text-2xs font-medium leading-none select-none',
    variants: {
      variant: {
        default: 'border-subtle bg-elevated text-secondary',
        accent: 'border-accent-border bg-accent-soft text-accent',
        live: 'border-transparent bg-live-soft text-live',
        danger: 'border-transparent bg-danger-soft text-danger',
        media: 'border-subtle bg-media-scrim text-on-media backdrop-blur-xs',
      },
      mono: {
        true: 'font-mono tabular-nums',
      },
    },
    defaultVariants: {
      variant: 'default',
    },
  });

  let {
    variant = 'default',
    mono = false,
    class: className,
    children,
  }: VariantProps<typeof badgeVariants> & {
    class?: string;
    children?: Snippet;
  } = $props();
</script>

<span class={cn(badgeVariants({ variant, mono }), className)}>
  {@render children?.()}
</span>
