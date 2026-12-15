# The Spool window (spool-app): library, player, trims, tags, settings, and onboarding.

# Navigation & sidebar
nav-library = Library
nav-all = All media
nav-clips = Clips
nav-screenshots = Screenshots
nav-favorites = Favorites
nav-games = Games
nav-games-size = Disk space used by every game
nav-tags = Tags
nav-settings = Settings
nav-setup-wizard = Setup wizard

# Daemon status & quick actions
daemon-online = Spool running
daemon-offline = Daemon stopped
daemon-recording = Recording
daemon-playing = Playing { $game }
daemon-action-clip = Save clip
daemon-action-screenshot = Screenshot
daemon-action-record-start = Record
daemon-action-record-stop = Stop recording
daemon-clip-saved = Clip saved
daemon-screenshot-saved = Screenshot saved
daemon-recording-started = Recording started
daemon-recording-stopped = Recording saved
daemon-action-error = Action failed: { $error }

# Library toolbar, filters & grid
library-search-placeholder = Search games or tags… (/)
library-search-clear = Clear search
library-sort-label = Sort by
library-sort-newest = Newest first
library-sort-oldest = Oldest first
library-sort-longest = Longest first
library-sort-shortest = Shortest first
library-sort-game = Game (A–Z)
library-count = { $count ->
    [one] { $count } item
   *[other] { $count } items
}
library-filter-clear = Clear filters
library-empty = No clips yet. Save one with Alt+F10, the default hotkey.
library-empty-hint = Start Spool in the background, play a game, and press your clip hotkey to capture the last moments.
library-no-results = No media matches your current filters.
library-error = Cannot read the library: { $error }
library-screenshot = Screenshot
library-favorite = Favorite
library-favorite-add = Add to favorites
library-favorite-remove = Remove from favorites
library-refresh = Refresh library
library-selected = { $count ->
    [one] { $count } item selected
   *[other] { $count } items selected
}
library-select-clear = Clear the selection
library-tag-selected = Add a tag to the selected items
library-delete-selected = { $count ->
    [one] Delete { $count } item
   *[other] Delete { $count } items
}
library-delete-selected-confirm = { $count ->
    [one] Confirm: delete { $count } item
   *[other] Confirm: delete { $count } items
}
library-deleted = { $count ->
    [one] { $count } item deleted
   *[other] { $count } items deleted
}
library-delete-failed = { $count ->
    [one] { $count } item could not be deleted: { $error }
   *[other] { $count } items could not be deleted: { $error }
}
library-layout = Layout
library-layout-grid = Grid
library-layout-list = List
library-day-today = Today
library-day-yesterday = Yesterday
library-menu = Actions for { $name }

# Player & inspector
player-back = Back to library
player-speed = Speed
player-audio = Audio track
player-open-folder = Open folder
player-details = Details
player-resolution = Resolution
player-size = Size
player-fps = Frame rate
player-codec = Codec
player-duration = Duration
player-date = Captured
player-path = File
player-shortcuts = Space: play/pause · J/K/L: shuttle · ,/.: previous/next frame · ←/→: seek 5s · I/O: trim marks · R: loop selection · M: mute · [/] or PgUp/PgDn: previous/next clip · F: favorite · Esc: back
player-prev = Previous clip
player-next = Next clip
player-loop = Loop selection
player-reverse = Reverse { $rate }×

# Tags (LIB-06)
tags-title = Tags
tags-placeholder = Add a tag…
tags-add = Add
tags-input-label = Add a tag
tags-remove = Remove tag { $tag }
tags-empty = No tags yet
tags-error = Cannot update tags: { $error }
details-title = Details
details-name = Title
details-notes = Notes
details-error = Cannot update the details: { $error }
markers-title = Markers
markers-seek = Go to the marker at { $time }
favorite-error = Cannot update favorite: { $error }

# Trims (EDT-01): the part of a clip between two marks, saved as a new clip.
trim-title = Lossless trim
trim-start = Start here
trim-end = End here
trim-reset = Reset
trim-save = Save trim
trim-saving = Saving…
trim-saved = Trim saved as a new clip
trim-hint = Starts on the keyframe at or before the start mark (up to 1 s earlier). Original clip is kept untouched.
trim-error = Cannot trim: { $error }
trim-handle-start = Selection start
trim-handle-end = Selection end
trim-range = Selection: { $start } – { $end } ({ $length })

# Exports (EDT-03, EDT-04): the clip re-encoded on the GPU to fit Discord's upload limits.
export-title = Export
export-preset-discord = Discord (10 MB)
export-preset-discord-nitro-basic = Discord Nitro Basic (50 MB)
export-preset-discord-nitro = Discord Nitro (500 MB)
export-save = Export
export-saving = Exporting…
export-saved = Export saved as a new clip
export-hint = Re-encoded on the GPU to fit the size, scaled down if needed. Original clip is kept untouched.
export-error = Cannot export: { $error }

# Discord webhook (SHR-03): the clip, or its share link, posted to a channel.
discord-post = Post to Discord
discord-posting = Posting…
discord-posted = Posted to Discord
discord-post-hint = Posts the file up to 10 MB, else its share link when it is synced. Set the webhook in Settings.
discord-post-error = Cannot post to Discord: { $error }

# Copies (SHR-01): the file on the clipboard, to paste into Discord, a chat or a folder.
copy = Copy file
copy-done = Copied to clipboard
copy-error = Cannot copy: { $error }

# Audio tracks, by the label spoold gives them in the sidecar.
track-mix = System audio + microphone
track-system-audio = System audio
track-microphone = Microphone

# Theme & language (UX-08, UX-09)
theme-label = Theme
theme-system = System
theme-dark = Dark
theme-light = Light
language-label = Language
language-auto = Automatic
language-en = English
language-fr = Français

# Settings
settings-title = Settings
settings-subtitle = Changes are saved to config.toml and applied automatically while the daemon is running.
settings-save = Save changes
settings-saving = Saving…
settings-saved = Settings saved
settings-reset = Discard
settings-open-config-folder = Open config folder
settings-tab-general = General
settings-tab-capture = Capture & Video
settings-tab-audio = Audio & Buffer
settings-tab-hotkeys = Hotkeys
settings-tab-games = Games & Privacy
settings-tab-storage = Storage & Retention
settings-error = Cannot load settings: { $error }
settings-save-error = Cannot save settings: { $error }

# Settings fields
field-video-resolution = Output resolution
field-video-fps = Frame rate (FPS)
field-video-quality = Quality preset
field-video-rate-control = Rate control
field-video-bitrate = Custom bitrate (kb/s)
field-video-qp = Custom QP
field-quality-low = Low
field-quality-medium = Medium
field-quality-high = High
field-quality-ultra = Ultra
field-quality-custom = Custom
field-capture-follow-game = Follow active game automatically
field-capture-follow-game-hint = Captures the detected game window while it runs, falling back to the main monitor.
field-capture-cursor = Show mouse cursor
field-capture-cursor-hint = Include the cursor in clips and screenshots (WGC only).
field-capture-backend = Capture backend
field-backend-auto = Automatic
field-backend-wgc = Windows Graphics Capture
field-backend-dxgi = DXGI Desktop Duplication
field-buffer-length = Replay buffer length (seconds)
field-buffer-after = Keep recording after clip (before + after)
field-buffer-after-off = Instant (0 s)
field-buffer-memory = Max buffer RAM (MB)
field-buffer-only-gaming = Run replay buffer only while gaming
field-buffer-only-gaming-hint = Starts capture only when a known game is detected and stops when you exit.
field-buffer-pause-lock = Pause when Windows is locked
field-buffer-pause-minimized = Pause when the game is minimized
field-buffer-pause-idle = Pause after inactivity
field-buffer-idle-off = Off
field-audio-system = Capture system audio
field-audio-system-mode = System audio source
field-audio-mode-all = All desktop audio
field-audio-mode-game = Active game only
field-audio-mode-exclude = Exclude an application
field-audio-exclude-app = Excluded application
field-audio-voice-app = Separate voice chat track
field-audio-voice-app-hint = Optional executable (e.g. Discord.exe) recorded on its own audio track.
field-audio-voice-volume = Voice chat volume
field-audio-mic = Capture microphone
field-audio-bitrate = Audio bitrate (kb/s)
field-hotkey-clip = Save replay clip
field-hotkey-screenshot = Take screenshot
field-hotkey-record = Start / stop manual recording
field-hotkey-mic-mute = Mute / unmute microphone
field-hotkey-mark = Mark this moment
field-hotkey-none = None
field-hotkey-short-clips = Short clip hotkeys
field-hotkey-short-add = Add short clip hotkey
field-hotkey-short-keys = Hotkey (e.g. Alt+F9)
field-hotkey-short-secs = Seconds
field-gamepad-title = Gamepad hotkeys (XInput)
field-gamepad-hint = Button combos such as LB+RB+Back or LS+RS. Buttons: LB, RB, LT, RT, LS, RS, Back, Start, DPadUp/Down/Left/Right, A, B, X, Y.
gamepad-record = Record
gamepad-press = Press buttons…
gamepad-record-hint = Press a button combo on your controller, then release. Press Escape to cancel.
field-games-custom = Custom games
field-games-custom-hint = Treat these executables as games even when no launcher lists them.
field-games-custom-exe = Executable (e.g. MyGame.exe)
field-games-custom-name = Display name
field-games-custom-add = Add game
field-games-exclude = Excluded applications
field-games-exclude-hint = Never detected as games and pauses monitor capture while in the foreground.
field-games-exclude-placeholder = Executable (e.g. KeePassXC.exe)
field-games-exclude-add = Add exclusion
field-storage-folder = Clips folder
field-storage-folder-hint = Leave empty to use the default folder: { $folder }
field-retention-days = Auto-delete clips older than (days)
field-retention-days-hint = Leave empty to disable age-based deletion.
field-retention-size = Max local library size (GB)
field-retention-size-hint = Leave empty to disable quota-based deletion.
field-retention-favorites = Always keep favorites
field-retention-synced = Only delete if synced remotely
field-compression-title = Deferred compression
field-compression-hint = Automatically re-encode older clips to HEVC or AV1 on the GPU when idle to save disk space. Original files are kept if the result is not smaller.
field-compression-enabled = Compress older clips in the background
field-compression-codec = Target codec
field-compression-quality = Compression quality
field-compression-after-hours = Compress clips older than (hours)
field-compression-after-hours-hint = Set to 0 to compress new clips as soon as you are idle.
field-compression-pause-gaming = Pause while a game is running
field-compression-skip-favorites = Skip favorite clips
field-feedback-sound = Play sound when clip is saved
field-feedback-notification = Show system notification
field-feedback-overlay = In-game notification overlay
field-feedback-overlay-hint = Borderless topmost banner (no injection, hidden from recordings)
field-feedback-overlay-position = Overlay position
overlay-pos-top-right = Top right
overlay-pos-top-left = Top left
overlay-pos-bottom-right = Bottom right
overlay-pos-bottom-left = Bottom left
field-api-enabled = Local HTTP API (Stream Deck, macros)
field-api-enabled-hint = Loopback only (127.0.0.1), never exposed on the network
field-api-port = API port
field-startup-login = Start Spool at login
field-updates-auto = Check for updates automatically (daily)
field-logs-level = Log verbosity
field-remove = Remove

# First-run wizard (UX-06)
wizard-title = Welcome to Spool
wizard-subtitle = Fast, local-first game clipping. No account, no telemetry.
wizard-step = Step { $current } of { $total }
wizard-step1-title = Quality & Capture
wizard-step1-desc = Choose how Spool records your gameplay. You can change these anytime in Settings.
wizard-step2-title = Replay Buffer & Audio
wizard-step2-desc = Configure how many seconds Spool keeps in memory and which audio tracks to record.
wizard-step3-title = Hotkeys & Preferences
wizard-step3-desc = Review your shortcuts and interface preferences.
wizard-back = Back
wizard-next = Next
wizard-skip = Skip for now
wizard-finish = Finish setup
wizard-updates-question = Check for updates automatically every day?
wizard-updates-yes = Yes, check daily
wizard-updates-no = No, only when I ask
wizard-updates-privacy = One HTTPS request to GitHub Releases with no identifier or telemetry. GitHub sees your IP address.

# Signed in-app updates (UX-12, UX-14, ADR-0011)
update-section-title = Software updates
update-current-version = Current version: v{ $version }
update-check-btn = Check for updates
update-checking = Checking…
update-up-to-date = You are up to date (v{ $version }).
update-available = Spool v{ $version } is available
update-badge = Update v{ $version }
update-release-notes = Release notes
update-install-btn = Download & install
update-check-error = Update check failed: { $error }
update-install-error = Update failed: { $error }
update-privacy-note = Sends one HTTPS GET request to GitHub Releases with no identifier or cookie. GitHub sees your IP address.
update-block-game = Close { $game } before installing an update.
update-block-recording = Stop the active recording before installing an update.
update-block-saving = Wait for the clip save to finish before installing.
update-block-uploading = Wait for the upload to finish before installing.
update-block-scoop = Managed by Scoop: run "scoop update spool" to update.
update-block-portable = Portable build: download the new version from the release notes.
update-modal-title = Install Spool v{ $version }?
update-modal-body = Spool will download the installer, verify its Ed25519 signature, restart the daemon, and clear the current replay buffer.
update-modal-cancel = Cancel
update-modal-confirm = Verify & install
update-modal-downloading = Downloading and verifying signature…
update-modal-progress = { $percent }% ({ $downloaded } / { $total })
field-update-channel = Update channel
update-channel-stable = Stable (releases only)
update-channel-beta = Beta (includes pre-releases)
wizard-gpu-detected = Detected GPU: { $gpu } ({ $encoder }) — recommended settings pre-selected.
field-capture-monitor = Monitor
field-monitor-primary = Primary monitor (default)
field-crashes-title = Local crash reports
field-crashes-hint = Minidumps and panic reports are saved locally only and never sent automatically.
field-crashes-open = Open crashes folder

hotkey-press = Press keys…
hotkey-cancel-hint = Click then press your shortcut (Esc to cancel)
daemon-action-start = Start daemon
daemon-started = Spool daemon started
daemon-start-error = Could not start daemon: { $error }
field-games-detected = Detected games ({ $count })
field-games-detected-hint = Automatically found from your local Steam, Epic, GOG and Battle.net libraries.
field-games-detected-search = Filter detected games…
field-games-detected-empty = No installed games detected yet.
field-audio-output-device = Output device
field-audio-system-volume = System volume
field-audio-input-device = Input device (microphone)
field-audio-mic-volume = Microphone volume
field-audio-device-default = Windows default
clip-delete = Delete
clip-delete-confirm = Confirm delete?
clip-deleted = Clip deleted
clip-delete-error = Could not delete clip: { $error }

# External storage & sync (Phase 3)
field-sync-title = External storage & sync
field-sync-summary = Queued: { $queued } · Uploading: { $uploading } · Synced: { $synced } · Failed: { $failed }
field-sync-retry = Retry failed
field-sync-retried = { $count ->
    [one] Re-queued { $count } failed upload
   *[other] Re-queued { $count } failed uploads
}
field-sync-pause-gaming = Pause uploads while a game is running
field-sync-concurrency = Max concurrent uploads
field-sync-bandwidth = Upload bandwidth limit (kb/s)
field-sync-bandwidth-hint = Leave empty for unlimited upload speed.
field-storage-backends = External storage
field-storage-backends-empty = No external storage yet: clips stay on this PC.
field-storage-test = Test
field-storage-test-ok = Connection OK ({ $count } remote objects)
field-storage-test-error = Connection failed: { $error }
storage-add = Add a storage
storage-add-confirm = Add
storage-kind = Type
storage-kind-gdrive = Google Drive
storage-kind-onedrive = OneDrive
storage-kind-dropbox = Dropbox
storage-kind-s3 = S3, R2, B2
storage-kind-webdav = WebDAV, Nextcloud
storage-kind-sftp = SFTP, NAS
storage-kind-local = Folder
storage-name = Name
storage-endpoint = Address
storage-endpoint-s3-hint = Leave the address empty for Amazon S3. Cloudflare R2, Backblaze B2 and MinIO give theirs.
storage-region = Region
storage-bucket = Bucket
storage-access-key = Access key ID
storage-secret-key = Secret access key
storage-username = User name
storage-password = Password
storage-sftp-endpoint = Server (host or host:port)
storage-key-path = SSH private key (optional)
storage-sftp-password = Password, or the key's passphrase
storage-path = Folder
storage-oauth-hint = Your browser opens so that you can allow Spool to upload there.
storage-secrets-hint = Passwords and keys go to the Windows Credential Manager, never to config.toml.
storage-upload = Upload
storage-upload-all = Every new clip
storage-upload-favorites = Favorites only
storage-upload-off = No automatic upload
storage-sign-in = Sign in
storage-sign-in-browser = Finish signing in in your browser.
storage-signed-in = Signed in to { $name }
storage-sign-in-error = Sign-in failed: { $error }
storage-added = { $name } added: save the settings to start uploading.
storage-add-error = Cannot add this storage: { $error }
storage-remove = Remove { $name }
storage-encrypt = Encrypt before upload (age)
storage-encrypt-hint = Clips are encrypted on this PC before leaving it. Public share links are disabled for encrypted storage.
storage-encrypt-badge = Encrypted
storage-encrypt-toggle = Toggle client-side encryption for { $name }
storage-encryption-title = Client-side encryption (age)
storage-encryption-none = No encryption key yet. Generate or import one to upload to encrypted storage.
storage-encryption-missing-warning = At least one storage has encryption enabled, but no key is stored yet.
storage-encryption-public-key = Public key
storage-encryption-generate = Generate key
storage-encryption-generated = Encryption key generated: save your recovery key somewhere safe.
storage-encryption-copy-recovery = Copy recovery key
storage-encryption-copied = Recovery key copied to clipboard.
storage-encryption-import = Import recovery key
storage-encryption-import-placeholder = Paste an age secret key (AGE-SECRET-KEY-...) or recovery file
storage-encryption-import-confirm = Import
storage-encryption-imported = Encryption key imported into the OS keychain.
storage-encryption-recovery-warning = Save this recovery key in a password manager or offline backup. Without it, encrypted clips cannot be decrypted.
storage-encryption-dismiss = I saved it
storage-encryption-error = Encryption key error: { $error }

# Discord Rich Presence (SHR-08)
field-discord-rpc = Discord Rich Presence
field-discord-rpc-hint = Shares detected game, buffer/recording state and session clip count with your local Discord client only — no account link, no network calls.
field-discord-show-game = Show detected game in Discord status
field-discord-show-clips = Show clips saved this session in Discord status
field-discord-app-id = Discord Application ID (optional)
field-discord-app-id-placeholder = Numeric ID (or SPOOL_DISCORD_APP_ID)
field-discord-webhook = Discord webhook
field-discord-webhook-set = Saved in the Windows Credential Manager
field-discord-webhook-save = Save
field-discord-webhook-remove = Remove
field-discord-webhook-saved = Discord webhook saved
field-discord-webhook-removed = Discord webhook removed
field-discord-webhook-hint = From the channel's Integrations > Webhooks. Kept in the OS keychain, never in config.toml; clips are only sent when you post one.



# Title bar, preview panel and sidebar status (UX-17)
titlebar-buffer = Buffer
titlebar-minimize = Minimize
titlebar-maximize = Maximize
titlebar-restore = Restore
titlebar-close = Close
inspector-show = Show preview panel
inspector-hide = Hide preview panel
inspector-open = Open in player
inspector-empty = Select a clip or screenshot to preview it here.
sidebar-storage-local = Local storage only
sidebar-sync-synced = { $count ->
    [one] { $count } clip synced
   *[other] { $count } clips synced
}
sidebar-sync-pending = { $count ->
    [one] { $count } upload pending
   *[other] { $count } uploads pending
}
sidebar-sync-failed = { $count ->
    [one] { $count } upload failed
   *[other] { $count } uploads failed
}
settings-wizard-hint = Run the first-launch setup again: quality, buffer, audio and hotkeys.
field-device-default = default
field-monitor-main = main
toast-region = Notifications
toast-dismiss = Dismiss
settings-loading = Loading…
share-link = Copy share link
share-link-copied = Share link copied
share-link-error = Cannot get share link: { $error }
media-load-error = Cannot load media file.
update-modal-mb = { $mb } MB

# Multiple destinations & custom sync rules (STO-12)
storage-rules-title = Sync rules
storage-rules-hint = Send clips to several destinations at once, or filter by game, tags or kind.
storage-rule-add = Add sync rule
storage-rule-name = Rule name
storage-rule-name-placeholder = NAS + Google Drive
storage-rule-destinations = Destinations
storage-rule-game = Game (optional)
storage-rule-game-placeholder = Counter-Strike 2
storage-rule-kind = Item kind
storage-rule-kind-any = Clips & screenshots
storage-rule-kind-clip = Clips only
storage-rule-kind-screenshot = Screenshots only
storage-rule-tags = Tags (comma-separated)
storage-rule-tags-placeholder = ace, clutch
storage-rule-save = Add rule
storage-rule-remove = Remove rule { $name }
inspector-destinations = Sync
inspector-destination-link = Copy share link from { $name }
sync-state-queued = Queued
sync-state-uploading = Uploading
sync-state-synced = Synced
sync-state-failed = Failed
sync-state-remote_only = Remote only

# Video codecs (ENC-06, ENC-07)
field-video-codec = Codec
field-codec-h264 = H.264 (default, best compatibility)
field-codec-hevc = HEVC / H.265 (smaller files)
field-codec-av1 = AV1 (smallest files, recent GPUs)
field-video-codec-hint = Falls back to hardware H.264 if your GPU does not support HEVC or AV1 encoding.

# HDR capture and tone-mapping (CAP-06, CAP-07)
field-video-hdr = HDR capture (10-bit PQ)
field-video-hdr-hint = Captures 10-bit BT.2020 PQ when your display is in HDR mode (upgrades H.264 to HEVC). Falls back to SDR on SDR displays.
export-hdr-tonemap-hint = HDR clip: automatically tone-mapped to SDR (BT.709) on export for universal playback.

# Long disk-backed replay buffer (BUF-06)
field-buffer-mode = Buffer storage
field-buffer-mode-ram = RAM (15 s – 10 min)
field-buffer-mode-disk = Disk rolling segments (up to 2 h)
field-buffer-mode-hint = Disk mode keeps up to 2 hours of rolling segments on disk with zero RAM growth and supports rewinding via `spool clip --ago`.
field-buffer-max-disk = Max buffer disk space (MB)
field-buffer-segment-secs = Segment duration (s)
field-buffer-disk-dir = Buffer folder (optional)
field-buffer-disk-dir-placeholder = Default Spool cache folder
