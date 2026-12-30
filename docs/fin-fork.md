# Themed WordCraft fork

This fork combines upstream v0.22.0 with the Classic and Pink interface work from `b05512d61`. It also includes the two-line compiler-lint compatibility fix from upstream `84a1b515d`.

- Shared palette source: Square Mail's `ui/themes.json`. Generated token digest: `c9d729477af79c5a3b558137b788005934512320a9608909f2e3426f7315f0b7`.
- Square caption, vector window controls, static sparkles and an optional bounded cursor trail. Reduced motion suppresses the trail.
- Original theme-driven Dock artwork. Signed app resources stay unchanged.
- Viewport crops retain native resolution. Each canvas has a 16 MiB and 8-entry offscreen cache limit. Adjacent pages use previews capped at 384 pixels. Visible textures, working buffers and other app memory are additional.
- Template previews and installed UI-font lookup run on bounded background workers.
- Mailings and Developer tabs start hidden. Explicit ribbon customizations remain editable.
- Updates come through [f1nb0 Apps](https://f1nb0.dev/apps/), never upstream's self-updater.

The Mac bundle identifier is `dev.f1nb0.wordcraft`. The launcher installs it at `~/Applications/f1nb0/WordCraft.app`. Official WordCraft uses a separate bundle and profile.

Settings, fonts, templates, recovery files and logs stay in `~/Library/Application Support/WordCraft Fin`. The first upgraded launch imports that profile's old `ui.json` into `config.toml`, retaining the renamed Citations tab's customization. The legacy file is retained. The official `WordCraft` profile is never imported.

Updating replaces the app bundle. Documents and settings stay outside it. Save and quit normally before installing. Keep a backup of documents and the profile when testing preview builds.

Screen raster changes do not change document layout, export geometry, hit testing or accessibility text. A newly visible uncached region waits for its first raster. Cancellation finishes the current tile before stopping. These cache limits are not a whole-app memory guarantee.
