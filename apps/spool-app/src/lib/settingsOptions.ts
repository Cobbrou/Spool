export const RESOLUTION_PRESETS = [
  { short: '720p', sub: '1280 × 720', label: '1280 × 720 (720p)', value: '1280x720', w: 1280, h: 720 },
  { short: '1080p', sub: '1920 × 1080', label: '1920 × 1080 (1080p)', value: '1920x1080', w: 1920, h: 1080 },
  { short: '1440p', sub: '2560 × 1440', label: '2560 × 1440 (1440p)', value: '2560x1440', w: 2560, h: 1440 },
  { short: '4K', sub: '3840 × 2160', label: '3840 × 2160 (4K)', value: '3840x2160', w: 3840, h: 2160 },
] as const;

export const FPS_OPTIONS = [30, 60, 120, 144, 240].map((v) => ({ value: v, label: `${v} FPS` }));

export const RATE_CONTROLS = (['vbr', 'cbr', 'cqp'] as const).map((v) => ({
  value: v,
  label: v.toUpperCase(),
}));

export const LOG_LEVELS = (['error', 'warn', 'info', 'debug', 'trace'] as const).map((v) => ({
  value: v,
  label: v[0].toUpperCase() + v.slice(1),
}));

export const AUDIO_BITRATES = [96, 128, 160, 192, 256].map((v) => ({
  value: v,
  label: `${v} kb/s`,
}));

export const QUALITY_KEYS = ['low', 'medium', 'high', 'ultra', 'custom'] as const;
