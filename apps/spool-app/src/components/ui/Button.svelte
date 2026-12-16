<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLButtonAttributes } from 'svelte/elements';
  import { tv, type VariantProps } from 'tailwind-variants';
  import { cn } from '../../lib/cn';

  const buttonVariants = tv({
    base: 'inline-flex items-center justify-center gap-1.5 rounded-md border font-medium whitespace-nowrap select-none cursor-pointer transition-all duration-150 ease-fluid active:scale-98 disabled:opacity-45 disabled:cursor-not-allowed disabled:active:scale-100',
    variants: {
      variant: {
        default: 'border-subtle bg-elevated text-foreground shadow-surface hover:bg-elevated-hover hover:border-strong',
        primary: 'border-accent bg-accent text-accent-foreground font-semibold hover:bg-accent-hover hover:border-accent-hover',
        danger: 'border-transparent bg-danger-soft text-danger hover:bg-danger hover:border-danger hover:text-on-media',
        ghost: 'border-transparent bg-transparent text-secondary hover:bg-elevated-hover hover:text-foreground',
        subtle: 'border-subtle bg-surface text-secondary hover:bg-elevated-hover hover:text-foreground hover:border-strong',
      },
      size: {
        xs: 'h-6 px-2 text-xs rounded-sm',
        sm: 'h-7 px-2.5 text-xs',
        md: 'h-8 px-3 text-sm',
        icon: 'size-7 p-0',
        'icon-sm': 'size-6 p-0 rounded-sm',
      },
    },
    defaultVariants: {
      variant: 'default',
      size: 'md',
    },
  });

  type Props = HTMLButtonAttributes &
    VariantProps<typeof buttonVariants> & {
      class?: string;
      children?: Snippet;
    };

  let {
    variant = 'default',
    size = 'md',
    type = 'button',
    class: className,
    children,
    ...rest
  }: Props = $props();
</script>

<button {type} class={cn(buttonVariants({ variant, size }), className)} {...rest}>
  {@render children?.()}
</button>
