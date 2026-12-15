# La fenêtre de Spool (spool-app) : bibliothèque, lecteur, extraits, tags, paramètres et assistant.

# Navigation et barre latérale
nav-library = Bibliothèque
nav-all = Tous les médias
nav-clips = Clips
nav-screenshots = Captures d'écran
nav-favorites = Favoris
nav-games = Jeux
nav-games-size = Espace disque occupé par tous les jeux
nav-tags = Tags
nav-settings = Paramètres
nav-setup-wizard = Assistant de configuration

# État du démon et actions rapides
daemon-online = Spool actif
daemon-offline = Démon arrêté
daemon-recording = Enregistrement
daemon-playing = En jeu : { $game }
daemon-action-clip = Enregistrer un clip
daemon-action-screenshot = Capture d'écran
daemon-action-record-start = Enregistrer
daemon-action-record-stop = Arrêter l'enregistrement
daemon-clip-saved = Clip enregistré
daemon-screenshot-saved = Capture enregistrée
daemon-recording-started = Enregistrement démarré
daemon-recording-stopped = Enregistrement sauvegardé
daemon-action-error = Échec de l'action : { $error }

# Barre d'outils, filtres et grille de la bibliothèque
library-search-placeholder = Rechercher un jeu ou un tag… (/)
library-search-clear = Effacer la recherche
library-sort-label = Trier par
library-sort-newest = Plus récents
library-sort-oldest = Plus anciens
library-sort-longest = Plus longs
library-sort-shortest = Plus courts
library-sort-game = Jeu (A–Z)
library-count = { $count ->
    [one] { $count } élément
   *[other] { $count } éléments
}
library-filter-clear = Effacer les filtres
library-empty = Aucun clip pour l'instant. Enregistrez-en un avec Alt+F10, le raccourci par défaut.
library-empty-hint = Lancez Spool en arrière-plan, jouez à un jeu et appuyez sur votre raccourci pour sauvegarder les derniers instants.
library-no-results = Aucun média ne correspond à vos filtres.
library-error = Impossible de lire la bibliothèque : { $error }
library-screenshot = Capture d'écran
library-favorite = Favori
library-favorite-add = Ajouter aux favoris
library-favorite-remove = Retirer des favoris
library-refresh = Actualiser la bibliothèque
library-selected = { $count ->
    [one] { $count } élément sélectionné
   *[other] { $count } éléments sélectionnés
}
library-select-clear = Effacer la sélection
library-tag-selected = Ajouter un tag aux éléments sélectionnés
library-delete-selected = { $count ->
    [one] Supprimer { $count } élément
   *[other] Supprimer { $count } éléments
}
library-delete-selected-confirm = { $count ->
    [one] Confirmer : supprimer { $count } élément
   *[other] Confirmer : supprimer { $count } éléments
}
library-deleted = { $count ->
    [one] { $count } élément supprimé
   *[other] { $count } éléments supprimés
}
library-delete-failed = { $count ->
    [one] { $count } élément n'a pas pu être supprimé : { $error }
   *[other] { $count } éléments n'ont pas pu être supprimés : { $error }
}
library-layout = Disposition
library-layout-grid = Grille
library-layout-list = Liste
library-day-today = Aujourd'hui
library-day-yesterday = Hier
library-menu = Actions pour { $name }

# Lecteur et inspecteur
player-back = Retour à la bibliothèque
player-speed = Vitesse
player-audio = Piste audio
player-open-folder = Ouvrir le dossier
player-details = Détails
player-resolution = Résolution
player-size = Taille
player-fps = Images/s
player-codec = Codec
player-duration = Durée
player-date = Capturé le
player-path = Fichier
player-shortcuts = Espace : lecture/pause · J/K/L : navette · ,/. : image précédente/suivante · ←/→ : ±5 s · I/O : bornes de découpe · R : boucle sur la sélection · M : muet · [/] ou PgPréc/PgSuiv : clip précédent/suivant · F : favori · Échap : retour
player-prev = Clip précédent
player-next = Clip suivant
player-loop = Boucler la sélection
player-reverse = Arrière { $rate }×

# Tags (LIB-06)
tags-title = Tags
tags-placeholder = Ajouter un tag…
tags-add = Ajouter
tags-input-label = Ajouter un tag
tags-remove = Retirer le tag { $tag }
tags-empty = Aucun tag
tags-error = Impossible de modifier les tags : { $error }
details-title = Détails
details-name = Titre
details-notes = Notes
details-error = Impossible de modifier les détails : { $error }
markers-title = Marqueurs
markers-seek = Aller au marqueur à { $time }
favorite-error = Impossible de modifier le favori : { $error }

# Extraits (EDT-01) : la partie d'un clip entre deux repères, enregistrée comme un nouveau clip.
trim-title = Découpe sans perte
trim-start = Début ici
trim-end = Fin ici
trim-reset = Réinitialiser
trim-save = Enregistrer l'extrait
trim-saving = Enregistrement…
trim-saved = Extrait enregistré comme nouveau clip
trim-hint = Commence sur l'image clé au début ou juste avant (jusqu'à 1 s plus tôt). Le clip d'origine est conservé.
trim-error = Impossible de couper : { $error }
trim-handle-start = Début de la sélection
trim-handle-end = Fin de la sélection
trim-range = Sélection : { $start } – { $end } ({ $length })

# Exports (EDT-03, EDT-04) : le clip réencodé sur le GPU pour tenir dans les limites d'envoi de Discord.
export-title = Export
export-preset-discord = Discord (10 Mo)
export-preset-discord-nitro-basic = Discord Nitro Basic (50 Mo)
export-preset-discord-nitro = Discord Nitro (500 Mo)
export-save = Exporter
export-saving = Export…
export-saved = Export enregistré comme nouveau clip
export-hint = Réencodé sur le GPU pour tenir dans la taille, réduit si besoin. Le clip d'origine est conservé.
export-error = Impossible d'exporter : { $error }

# Webhook Discord (SHR-03) : le clip, ou son lien de partage, publié dans un salon.
discord-post = Publier sur Discord
discord-posting = Publication…
discord-posted = Publié sur Discord
discord-post-hint = Publie le fichier jusqu'à 10 Mo, sinon son lien de partage s'il est synchronisé. Le webhook se règle dans les Paramètres.
discord-post-error = Impossible de publier sur Discord : { $error }

# Copies (SHR-01) : le fichier dans le presse-papiers, à coller dans Discord, une discussion ou un dossier.
copy = Copier le fichier
copy-done = Copié dans le presse-papiers
copy-error = Impossible de copier : { $error }

# Pistes audio, d'après le libellé que spoold leur donne dans le sidecar.
track-mix = Son du système + micro
track-system-audio = Son du système
track-microphone = Microphone

# Thème et langue (UX-08, UX-09)
theme-label = Thème
theme-system = Système
theme-dark = Sombre
theme-light = Clair
language-label = Langue
language-auto = Automatique
language-en = English
language-fr = Français

# Paramètres
settings-title = Paramètres
settings-subtitle = Les modifications sont enregistrées dans config.toml et appliquées automatiquement lorsque le démon tourne.
settings-save = Enregistrer
settings-saving = Enregistrement…
settings-saved = Paramètres enregistrés
settings-reset = Annuler
settings-open-config-folder = Ouvrir le dossier de config
settings-tab-general = Général
settings-tab-capture = Capture et vidéo
settings-tab-audio = Audio et tampon
settings-tab-hotkeys = Raccourcis
settings-tab-games = Jeux et vie privée
settings-tab-storage = Stockage et rétention
settings-error = Impossible de charger les paramètres : { $error }
settings-save-error = Impossible d'enregistrer les paramètres : { $error }

# Champs des paramètres
field-video-resolution = Résolution de sortie
field-video-fps = Fréquence d'images (FPS)
field-video-quality = Profil de qualité
field-video-rate-control = Contrôle du débit
field-video-bitrate = Débit personnalisé (kb/s)
field-video-qp = QP personnalisé
field-quality-low = Basse
field-quality-medium = Moyenne
field-quality-high = Haute
field-quality-ultra = Ultra
field-quality-custom = Personnalisée
field-capture-follow-game = Suivre automatiquement le jeu actif
field-capture-follow-game-hint = Capture la fenêtre du jeu détecté pendant qu'il tourne, puis revient à l'écran principal.
field-capture-cursor = Afficher le curseur de la souris
field-capture-cursor-hint = Inclut le curseur dans les clips et captures (WGC uniquement).
field-capture-backend = Moteur de capture
field-backend-auto = Automatique
field-backend-wgc = Windows Graphics Capture
field-backend-dxgi = DXGI Desktop Duplication
field-buffer-length = Durée du tampon de replay (secondes)
field-buffer-after = Continuer après le raccourci (avant + après)
field-buffer-after-off = Instantané (0 s)
field-buffer-memory = Mémoire maximale du tampon (Mo)
field-buffer-only-gaming = Activer le tampon uniquement en jeu
field-buffer-only-gaming-hint = Démarre la capture uniquement lorsqu'un jeu connu est détecté et l'arrête à sa fermeture.
field-buffer-pause-lock = Mettre en pause si Windows est verrouillé
field-buffer-pause-minimized = Mettre en pause si le jeu est minimisé
field-buffer-pause-idle = Mettre en pause après inactivité
field-buffer-idle-off = Désactivé
field-audio-system = Capturer le son du système
field-audio-system-mode = Source du son système
field-audio-mode-all = Tout le son du bureau
field-audio-mode-game = Jeu actif uniquement
field-audio-mode-exclude = Exclure une application
field-audio-exclude-app = Application exclue
field-audio-voice-app = Piste chat vocal séparée
field-audio-voice-app-hint = Exécutable optionnel (ex. Discord.exe) enregistré sur sa propre piste audio.
field-audio-voice-volume = Volume du chat vocal
field-audio-mic = Capturer le microphone
field-audio-bitrate = Débit audio (kb/s)
field-hotkey-clip = Enregistrer un clip
field-hotkey-screenshot = Prendre une capture d'écran
field-hotkey-record = Démarrer / arrêter l'enregistrement manuel
field-hotkey-mic-mute = Couper / activer le micro
field-hotkey-mark = Marquer ce moment
field-hotkey-none = Aucun
field-hotkey-short-clips = Raccourcis de clips courts
field-hotkey-short-add = Ajouter un raccourci court
field-hotkey-short-keys = Raccourci (ex. Alt+F9)
field-hotkey-short-secs = Secondes
field-gamepad-title = Raccourcis manette (XInput)
field-gamepad-hint = Combinaisons comme LB+RB+Back ou LS+RS. Boutons : LB, RB, LT, RT, LS, RS, Back, Start, DPadUp/Down/Left/Right, A, B, X, Y.
gamepad-record = Enregistrer
gamepad-press = Appuyez…
gamepad-record-hint = Appuyez sur une combinaison sur la manette, puis relâchez. Échap pour annuler.
field-games-custom = Jeux personnalisés
field-games-custom-hint = Traite ces exécutables comme des jeux même s'ils ne viennent pas d'un launcher.
field-games-custom-exe = Exécutable (ex. MonJeu.exe)
field-games-custom-name = Nom affiché
field-games-custom-add = Ajouter un jeu
field-games-exclude = Applications exclues
field-games-exclude-hint = Jamais détectées comme jeux et mettent en pause la capture d'écran lorsqu'elles sont au premier plan.
field-games-exclude-placeholder = Exécutable (ex. KeePassXC.exe)
field-games-exclude-add = Ajouter une exclusion
field-storage-folder = Dossier des clips
field-storage-folder-hint = Laissez vide pour utiliser le dossier par défaut : { $folder }
field-retention-days = Supprimer automatiquement les clips de plus de (jours)
field-retention-days-hint = Laissez vide pour désactiver la suppression par ancienneté.
field-retention-size = Taille maximale de la bibliothèque locale (Go)
field-retention-size-hint = Laissez vide pour désactiver le quota de disque.
field-retention-favorites = Toujours conserver les favoris
field-retention-synced = Supprimer uniquement si synchronisé à distance
field-compression-title = Compression différée
field-compression-hint = Ré-encode automatiquement les anciens clips en HEVC ou AV1 sur le GPU en arrière-plan pour économiser de l'espace disque. Le fichier d'origine est conservé si le résultat n'est pas plus petit.
field-compression-enabled = Compresser les anciens clips en arrière-plan
field-compression-codec = Codec cible
field-compression-quality = Qualité de compression
field-compression-after-hours = Compresser les clips de plus de (heures)
field-compression-after-hours-hint = Mettez 0 pour compresser les nouveaux clips dès que le PC est inactif.
field-compression-pause-gaming = Mettre en pause pendant qu'un jeu tourne
field-compression-skip-favorites = Ignorer les favoris
field-feedback-sound = Jouer un son à l'enregistrement d'un clip
field-feedback-notification = Afficher une notification système
field-feedback-overlay = Overlay de notification en jeu
field-feedback-overlay-hint = Bandeau sans bordure au premier plan (sans injection, invisible dans les clips)
field-feedback-overlay-position = Position de l'overlay
overlay-pos-top-right = Haut droite
overlay-pos-top-left = Haut gauche
overlay-pos-bottom-right = Bas droite
overlay-pos-bottom-left = Bas gauche
field-api-enabled = API HTTP locale (Stream Deck, macros)
field-api-enabled-hint = Boucle locale uniquement (127.0.0.1), jamais exposée sur le réseau
field-api-port = Port de l'API
field-startup-login = Lancer Spool au démarrage de Windows
field-updates-auto = Vérifier automatiquement les mises à jour (tous les jours)
field-logs-level = Niveau de détail des journaux
field-remove = Retirer

# Assistant de premier lancement (UX-06)
wizard-title = Bienvenue sur Spool
wizard-subtitle = Capture de jeu rapide et locale. Sans compte, sans télémétrie.
wizard-step = Étape { $current } sur { $total }
wizard-step1-title = Qualité et capture
wizard-step1-desc = Choisissez comment Spool enregistre vos parties. Tout reste modifiable dans les Paramètres.
wizard-step2-title = Tampon de replay et audio
wizard-step2-desc = Réglez la durée conservée en mémoire et les pistes audio à enregistrer.
wizard-step3-title = Raccourcis et préférences
wizard-step3-desc = Vérifiez vos raccourcis clavier et les préférences d'interface.
wizard-back = Précédent
wizard-next = Suivant
wizard-skip = Passer pour l'instant
wizard-finish = Terminer la configuration
wizard-updates-question = Vérifier automatiquement les mises à jour chaque jour ?
wizard-updates-yes = Oui, vérifier chaque jour
wizard-updates-no = Non, uniquement à ma demande
wizard-updates-privacy = Une requête HTTPS vers GitHub Releases sans identifiant ni télémétrie. GitHub voit votre adresse IP.

# Mises à jour signées intégrées (UX-12, UX-14, ADR-0011)
update-section-title = Mises à jour
update-current-version = Version actuelle : v{ $version }
update-check-btn = Vérifier les mises à jour
update-checking = Vérification…
update-up-to-date = Vous utilisez déjà la dernière version (v{ $version }).
update-available = Spool v{ $version } est disponible
update-badge = Mise à jour v{ $version }
update-release-notes = Notes de version
update-install-btn = Télécharger et installer
update-check-error = Échec de la vérification : { $error }
update-install-error = Échec de la mise à jour : { $error }
update-privacy-note = Envoie une requête HTTPS GET vers GitHub Releases sans identifiant ni cookie. GitHub voit votre adresse IP.
update-block-game = Fermez { $game } avant d'installer une mise à jour.
update-block-recording = Arrêtez l'enregistrement en cours avant d'installer une mise à jour.
update-block-saving = Attendez la fin de l'enregistrement du clip avant d'installer.
update-block-uploading = Attendez la fin de l'envoi avant d'installer.
update-block-scoop = Géré par Scoop : lancez « scoop update spool » pour mettre à jour.
update-block-portable = Version portable : téléchargez la nouvelle version depuis les notes de version.
update-modal-title = Installer Spool v{ $version } ?
update-modal-body = Spool va télécharger l'installeur, vérifier sa signature Ed25519, redémarrer le démon et vider le tampon de replay actuel.
update-modal-cancel = Annuler
update-modal-confirm = Vérifier et installer
update-modal-downloading = Téléchargement et vérification de la signature…
update-modal-progress = { $percent } % ({ $downloaded } / { $total })
field-update-channel = Canal de mise à jour
update-channel-stable = Stable (versions finales uniquement)
update-channel-beta = Bêta (inclut les pré-versions)
wizard-gpu-detected = GPU détecté : { $gpu } ({ $encoder }) — réglages recommandés présélectionnés.
field-capture-monitor = Écran
field-monitor-primary = Écran principal (par défaut)
field-crashes-title = Rapports de plantage locaux
field-crashes-hint = Les minidumps et rapports sont gardés uniquement en local et jamais envoyés automatiquement.
field-crashes-open = Ouvrir le dossier des plantages

hotkey-press = Appuyez sur une touche…
hotkey-cancel-hint = Cliquez puis appuyez sur le raccourci (Échap pour annuler)
daemon-action-start = Démarrer le démon
daemon-started = Démon Spool démarré
daemon-start-error = Impossible de démarrer le démon : { $error }
field-games-detected = Jeux détectés ({ $count })
field-games-detected-hint = Trouvés automatiquement dans vos bibliothèques locales Steam, Epic, GOG et Battle.net.
field-games-detected-search = Filtrer les jeux détectés…
field-games-detected-empty = Aucun jeu installé détecté pour l'instant.
field-audio-output-device = Périphérique de sortie audio
field-audio-system-volume = Volume du son système
field-audio-input-device = Périphérique d'entrée (micro)
field-audio-mic-volume = Volume du microphone
field-audio-device-default = Par défaut (Windows)
clip-delete = Supprimer
clip-delete-confirm = Confirmer ?
clip-deleted = Clip supprimé
clip-delete-error = Impossible de supprimer le clip : { $error }

# Stockage externe et synchronisation (Phase 3)
field-sync-title = Stockage externe et synchronisation
field-sync-summary = En file : { $queued } · En cours : { $uploading } · Synchronisés : { $synced } · Échecs : { $failed }
field-sync-retry = Réessayer les échecs
field-sync-retried = { $count ->
    [one] { $count } envoi remis en file
   *[other] { $count } envois remis en file
}
field-sync-pause-gaming = Mettre en pause les envois pendant un jeu
field-sync-concurrency = Envois simultanés max
field-sync-bandwidth = Limite de bande passante (kb/s)
field-sync-bandwidth-hint = Laissez vide pour une vitesse d'envoi illimitée.
field-storage-backends = Stockage externe
field-storage-backends-empty = Aucun stockage externe : les clips restent sur ce PC.
field-storage-test = Tester
field-storage-test-ok = Connexion OK ({ $count } objets distants)
field-storage-test-error = Échec de connexion : { $error }
storage-add = Ajouter un stockage
storage-add-confirm = Ajouter
storage-kind = Type
storage-kind-gdrive = Google Drive
storage-kind-onedrive = OneDrive
storage-kind-dropbox = Dropbox
storage-kind-s3 = S3, R2, B2
storage-kind-webdav = WebDAV, Nextcloud
storage-kind-sftp = SFTP, NAS
storage-kind-local = Dossier
storage-name = Nom
storage-endpoint = Adresse
storage-endpoint-s3-hint = Laissez l'adresse vide pour Amazon S3. Cloudflare R2, Backblaze B2 et MinIO donnent la leur.
storage-region = Région
storage-bucket = Bucket
storage-access-key = ID de clé d'accès
storage-secret-key = Clé d'accès secrète
storage-username = Nom d'utilisateur
storage-password = Mot de passe
storage-sftp-endpoint = Serveur (hôte ou hôte:port)
storage-key-path = Clé privée SSH (facultatif)
storage-sftp-password = Mot de passe, ou phrase secrète de la clé
storage-path = Dossier
storage-oauth-hint = Votre navigateur s'ouvre pour autoriser Spool à y envoyer vos clips.
storage-secrets-hint = Mots de passe et clés vont dans le Gestionnaire d'identification de Windows, jamais dans config.toml.
storage-upload = Envoi
storage-upload-all = Chaque nouveau clip
storage-upload-favorites = Favoris seulement
storage-upload-off = Pas d'envoi automatique
storage-sign-in = Se connecter
storage-sign-in-browser = Terminez la connexion dans votre navigateur.
storage-signed-in = Connecté à { $name }
storage-sign-in-error = Échec de la connexion : { $error }
storage-added = { $name } ajouté : enregistrez les paramètres pour lancer les envois.
storage-add-error = Impossible d'ajouter ce stockage : { $error }
storage-remove = Retirer { $name }
storage-encrypt = Chiffrer avant envoi (age)
storage-encrypt-hint = Les clips sont chiffrés sur ce PC avant l'envoi. Les liens de partage publics sont désactivés pour un stockage chiffré.
storage-encrypt-badge = Chiffré
storage-encrypt-toggle = Activer ou désactiver le chiffrement pour { $name }
storage-encryption-title = Chiffrement côté client (age)
storage-encryption-none = Aucune clé de chiffrement pour l'instant. Générez-en une ou importez une clé de récupération pour envoyer vers un stockage chiffré.
storage-encryption-missing-warning = Au moins un stockage a le chiffrement activé, mais aucune clé n'est enregistrée.
storage-encryption-public-key = Clé publique
storage-encryption-generate = Générer une clé
storage-encryption-generated = Clé de chiffrement générée : conservez votre clé de récupération en lieu sûr.
storage-encryption-copy-recovery = Copier la clé de récupération
storage-encryption-copied = Clé de récupération copiée dans le presse-papiers.
storage-encryption-import = Importer une clé
storage-encryption-import-placeholder = Collez une clé secrète age (AGE-SECRET-KEY-...) ou un fichier de récupération
storage-encryption-import-confirm = Importer
storage-encryption-imported = Clé de chiffrement importée dans le trousseau système.
storage-encryption-recovery-warning = Enregistrez cette clé de récupération dans un gestionnaire de mots de passe ou une sauvegarde hors ligne. Sans elle, les clips chiffrés ne pourront pas être déchiffrés.
storage-encryption-dismiss = C'est enregistré
storage-encryption-error = Erreur de clé de chiffrement : { $error }

# Discord Rich Presence (SHR-08)
field-discord-rpc = Discord Rich Presence
field-discord-rpc-hint = Partage le jeu détecté, l'état du tampon/enregistrement et les clips de la session uniquement via le client Discord local — sans lien de compte ni appel réseau.
field-discord-show-game = Afficher le jeu détecté dans le statut Discord
field-discord-show-clips = Afficher le nombre de clips de la session dans le statut Discord
field-discord-app-id = ID d'application Discord (optionnel)
field-discord-app-id-placeholder = ID numérique (ou SPOOL_DISCORD_APP_ID)
field-discord-webhook = Webhook Discord
field-discord-webhook-set = Enregistré dans le Gestionnaire d'identification Windows
field-discord-webhook-save = Enregistrer
field-discord-webhook-remove = Supprimer
field-discord-webhook-saved = Webhook Discord enregistré
field-discord-webhook-removed = Webhook Discord supprimé
field-discord-webhook-hint = Depuis Intégrations > Webhooks du salon. Gardé dans le trousseau du système, jamais dans config.toml ; un clip n'est envoyé que quand vous le publiez.



# Barre de titre, panneau d'aperçu et état de la barre latérale (UX-17)
titlebar-buffer = Tampon
titlebar-minimize = Réduire
titlebar-maximize = Agrandir
titlebar-restore = Restaurer
titlebar-close = Fermer
inspector-show = Afficher le panneau d'aperçu
inspector-hide = Masquer le panneau d'aperçu
inspector-open = Ouvrir dans le lecteur
inspector-empty = Sélectionnez un clip ou une capture pour l'afficher ici.
sidebar-storage-local = Stockage local uniquement
sidebar-sync-synced = { $count ->
    [one] { $count } clip synchronisé
   *[other] { $count } clips synchronisés
}
sidebar-sync-pending = { $count ->
    [one] { $count } envoi en attente
   *[other] { $count } envois en attente
}
sidebar-sync-failed = { $count ->
    [one] { $count } envoi en échec
   *[other] { $count } envois en échec
}
settings-wizard-hint = Relancer la configuration du premier démarrage : qualité, tampon, audio et raccourcis.
field-device-default = par défaut
field-monitor-main = principal
toast-region = Notifications
toast-dismiss = Fermer
settings-loading = Chargement…
share-link = Copier le lien
share-link-copied = Lien de partage copié
share-link-error = Impossible d'obtenir le lien : { $error }
media-load-error = Impossible de charger le fichier média.
update-modal-mb = { $mb } Mo

# Destinations multiples et règles de synchronisation (STO-12)
storage-rules-title = Règles de synchronisation
storage-rules-hint = Envoyez un clip vers plusieurs destinations à la fois, ou filtrez par jeu, étiquettes ou type.
storage-rule-add = Ajouter une règle
storage-rule-name = Nom de la règle
storage-rule-name-placeholder = NAS + Google Drive
storage-rule-destinations = Destinations
storage-rule-game = Jeu (optionnel)
storage-rule-game-placeholder = Counter-Strike 2
storage-rule-kind = Type d'élément
storage-rule-kind-any = Clips et captures
storage-rule-kind-clip = Clips uniquement
storage-rule-kind-screenshot = Captures uniquement
storage-rule-tags = Étiquettes (séparées par des virgules)
storage-rule-tags-placeholder = ace, clutch
storage-rule-save = Ajouter la règle
storage-rule-remove = Supprimer la règle { $name }
inspector-destinations = Synchronisation
inspector-destination-link = Copier le lien depuis { $name }
sync-state-queued = En file
sync-state-uploading = Envoi
sync-state-synced = Synchronisé
sync-state-failed = Échec
sync-state-remote_only = Distant uniquement

# Codecs vidéo (ENC-06, ENC-07)
field-video-codec = Codec
field-codec-h264 = H.264 (par défaut, compatibilité maximale)
field-codec-hevc = HEVC / H.265 (fichiers plus légers)
field-codec-av1 = AV1 (fichiers les plus légers, GPU récents)
field-video-codec-hint = Bascule automatiquement sur H.264 matériel si le GPU ne prend pas en charge HEVC ou AV1.

# Capture HDR et tone-mapping (CAP-06, CAP-07)
field-video-hdr = Capture HDR (10 bits PQ)
field-video-hdr-hint = Capture en 10 bits BT.2020 PQ lorsque l’écran est en mode HDR (bascule H.264 vers HEVC). Reste en SDR sur un écran SDR.
export-hdr-tonemap-hint = Clip HDR : converti automatiquement en SDR (BT.709) par tone-mapping à l’export pour une lecture universelle.

# Buffer long sur disque (BUF-06)
field-buffer-mode = Stockage du buffer
field-buffer-mode-ram = RAM (15 s – 10 min)
field-buffer-mode-disk = Disque en segments glissants (jusqu’à 2 h)
field-buffer-mode-hint = Le mode disque conserve jusqu’à 2 heures en segments glissants sans saturer la RAM et permet de rembobiner via `spool clip --ago`.
field-buffer-max-disk = Espace disque max du buffer (Mo)
field-buffer-segment-secs = Durée d’un segment (s)
field-buffer-disk-dir = Dossier du buffer (optionnel)
field-buffer-disk-dir-placeholder = Dossier cache Spool par défaut
