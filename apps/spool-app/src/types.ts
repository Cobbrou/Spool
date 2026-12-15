export type MediaKind = 'clip' | 'screenshot';

export type Item = {
  path: string;
  thumbnail: string | null;
  /// Size of the file in bytes (LIB-13).
  size_bytes?: number;
  id: string;
  kind?: MediaKind;
  created_at: string;
  game: {
    name: string;
    exe?: string;
    steam_app_id?: number;
  };
  duration_ms: number;
  video: {
    codec: string;
    width: number;
    height: number;
    fps: number;
    hdr?: boolean;
  };
  audio_tracks: { label: string; codec?: string }[];
  tags: string[];
  favorite: boolean;
  title?: string;
  notes?: string;
  markers_ms?: number[];
};

export type SortOption = 'newest' | 'oldest' | 'longest' | 'shortest' | 'game';
export type FilterKind = 'all' | 'clip' | 'screenshot';
export type ThemeMode = 'system' | 'dark' | 'light';

export type DaemonInfo = {
  version: string;
  uptime_secs: number;
  buffer_secs: number;
  skipped_frames: number;
  clips_folder: string;
  game: string | null;
  recording: boolean;
  duplicated_frames: number;
  recording_dropped_packets: number;
  audio_discontinuities: number;
  stopped_threads: string[];
};

export type ShortClip = {
  keys: string;
  secs: number;
};

export type CustomGame = {
  exe: string;
  name: string;
};

export type SyncSettings = {
  pause_while_gaming: boolean;
  max_concurrent_uploads: number;
  bandwidth_limit_kbps: number | null;
};

export type StorageBackendConfig =
  | {
      id: string;
      name: string;
      enabled: boolean;
      root: string;
      encrypt?: boolean;
      type: 's3';
      endpoint?: string | null;
      region?: string;
      bucket: string;
      public_url?: string | null;
      presign_expiry_secs?: number | null;
      force_path_style?: boolean;
    }
  | {
      id: string;
      name: string;
      enabled: boolean;
      root: string;
      encrypt?: boolean;
      type: 'webdav';
      endpoint: string;
      username?: string | null;
    }
  | {
      id: string;
      name: string;
      enabled: boolean;
      root: string;
      encrypt?: boolean;
      type: 'gdrive' | 'onedrive' | 'dropbox';
      client_id?: string | null;
    }
  | {
      id: string;
      name: string;
      enabled: boolean;
      root: string;
      encrypt?: boolean;
      type: 'sftp';
      endpoint: string;
      user: string;
      key_path?: string | null;
    }
  | {
      id: string;
      name: string;
      enabled: boolean;
      root: string;
      encrypt?: boolean;
      type: 'local';
      path: string;
    };

export type SyncRule = {
  name: string;
  enabled: boolean;
  when: {
    favorite?: boolean | null;
    game?: string | null;
    tags?: string[];
    kind?: string | null;
  };
  upload_to: string[];
};

export type QueueSummary = {
  queued: number;
  uploading: number;
  synced: number;
  failed: number;
  remote_only: number;
};

export type SyncState = 'queued' | 'uploading' | 'synced' | 'failed' | 'remote_only';

export type ClipDestinationStatus = {
  backend_id: string;
  backend_name: string;
  status: SyncState;
  last_error: string | null;
  encrypted: boolean;
};

export type Config = {
  hotkeys: {
    save_clip: string;
    screenshot: string;
    record: string;
    mic_mute: string;
    mark: string;
    short_clips: ShortClip[];
    gamepad_save_clip: string;
    gamepad_screenshot: string;
    gamepad_record: string;
    gamepad_mic_mute: string;
    gamepad_mark: string;
  };
  buffer: {
    mode: 'ram' | 'disk';
    length_secs: number;
    after_secs: number;
    max_memory_mb: number;
    max_disk_mb: number;
    segment_secs: number;
    disk_dir: string | null;
    only_while_gaming: boolean;
    pause_on_lock: boolean;
    pause_when_minimized: boolean;
    pause_after_idle_secs: number | null;
  };
  capture: {
    window: string | null;
    monitor: string | null;
    follow_game: boolean;
    cursor: boolean;
    backend: 'auto' | 'wgc' | 'dxgi';
  };
  games: {
    custom: CustomGame[];
    exclude: string[];
    profiles: Record<string, Record<string, unknown>>;
  };
  video: {
    width: number;
    height: number;
    fps: number;
    codec: 'h264' | 'hevc' | 'av1';
    hdr: boolean;
    quality: 'low' | 'medium' | 'high' | 'ultra' | 'custom';
    rate_control: 'cbr' | 'vbr' | 'cqp';
    bitrate_kbps: number;
    qp: number;
    adapter: number;
    min_update_interval_ms: number | null;
  };
  audio: {
    system: boolean;
    system_mode: 'all' | 'game_only' | 'exclude_app';
    exclude_app: string | null;
    system_device: string | null;
    system_volume: number;
    microphone: boolean;
    microphone_device: string | null;
    microphone_volume: number;
    voice_app: string | null;
    voice_volume: number;
    bitrate_kbps: number;
  };
  storage: {
    folder: string | null;
    sync: SyncSettings;
    backends: StorageBackendConfig[];
    rules: SyncRule[];
  };
  retention: {
    local: {
      delete_after_days: number | null;
      max_size_gb: number | null;
      keep_favorites: boolean;
      only_if_synced: boolean;
    };
  };
  compression: {
    enabled: boolean;
    codec: 'hevc' | 'av1';
    quality: 'low' | 'medium' | 'high' | 'ultra';
    after_hours: number;
    pause_while_gaming: boolean;
    skip_favorites: boolean;
  };
  feedback: {
    sound: boolean;
    notification: boolean;
    overlay: boolean;
    overlay_position: 'top-right' | 'top-left' | 'bottom-right' | 'bottom-left';
  };
  discord: {
    rich_presence: boolean;
    show_game: boolean;
    show_clip_count: boolean;
    application_id: string | null;
  };
  api: {
    enabled: boolean;
    port: number;
    require_token: boolean;
  };
  startup: {
    at_login: boolean;
  };
  updates: {
    check_automatically: boolean;
    channel: 'stable' | 'beta';
  };
  logs: {
    level: 'error' | 'warn' | 'info' | 'debug' | 'trace';
  };
};

export type ConfigState = {
  config: Config;
  first_run: boolean;
  config_path: string;
  default_clips_dir: string | null;
};

export type AudioDeviceInfo = {
  id: string;
  name: string;
  is_default: boolean;
};

export type AudioDevices = {
  outputs: AudioDeviceInfo[];
  inputs: AudioDeviceInfo[];
};

export type ToastMessage = {
  id: number;
  text: string;
  tone: 'info' | 'success' | 'error';
};

export type InstallSource = 'installer' | 'scoop' | 'portable';

export type InstallBlocker =
  | { kind: 'game_running'; game: string }
  | { kind: 'recording_active' }
  | { kind: 'save_in_progress' }
  | { kind: 'upload_in_progress' }
  | { kind: 'managed_externally'; install_source: InstallSource };

export type AvailableUpdate = {
  version: string;
  notes_url: string;
  pub_date: string | null;
};

export type UpdateCheckResult = {
  current_version: string;
  available: AvailableUpdate | null;
  install_source: InstallSource;
  blocker: InstallBlocker | null;
};

export type UpdateProgress = {
  downloaded: number;
  total: number | null;
};

export type ProbedDisplay = {
  name: string;
  width: number;
  height: number;
  refresh_hz: number | null;
  main: boolean;
};

export type ProbedAdapter = {
  index: number;
  name: string;
  driver: string | null;
  dedicated_mb: number;
  software: boolean;
  hardware_encoder: string | null;
  supported_codecs?: ('h264' | 'hevc' | 'av1')[];
  displays: ProbedDisplay[];
};

export type RecommendedSettings = {
  adapter: number;
  encoder: string;
  hardware: boolean;
  width: number;
  height: number;
  fps: number;
  quality: 'low' | 'medium' | 'high' | 'ultra' | 'custom';
  rate_control: 'cbr' | 'vbr' | 'cqp';
};

export type ProbeReport = {
  adapters: ProbedAdapter[];
  software_fallback: boolean;
  recommended: RecommendedSettings;
};

export type GameArtworkInfo = {
  icon: string | null;
  cover: string | null;
  header: string | null;
};

