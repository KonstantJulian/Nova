# Changelog

All notable changes to **NOVA Launcher** are documented in this file.

The project follows the principles of [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Until the 1.0 release is published, changes are recorded under **Unreleased**.

## [Unreleased] — NOVA 1.0.0 development

### Added

- **Profile duplication:** create an independent Prism Launcher profile from an existing instance.
- **Profile backups:** create local profile backups, list available backups, and restore a selected backup.
- **System Center:** display detected operating-system, kernel, processor, memory, graphics, and storage information.
- **Optional Balanced optimization preset:** request compatible optimization projects from Modrinth during profile creation. The preset is optional and is unavailable for Vanilla profiles.
- **Download Center foundation:** a session activity view for Modrinth installs and updates, with running, completed, and failed states.
- **Modrinth update tracking:** record versions installed through NOVA and check for compatible updates for tracked mods.

### Changed

- The profile creation flow can optionally create a profile with the Balanced optimization preset.
- Profile management now includes entry points for duplication and backup operations.
- A dedicated System Center page is available in the launcher interface.
- Modrinth remains the sole catalogue provider in the current product direction. CurseForge integration is not part of this release scope.

### Reliability and safety

- Profile backup and restore operations use separate local NOVA storage rather than modifying the original backup source.
- The profile copy routine skips symbolic links instead of following them.
- The update-manager patch stages replacement mod files before swapping them into the profile and attempts to restore the previous files if the update transaction fails.
- The existing Modrinth download path continues to validate downloaded file size and available SHA-1/SHA-512 checksums.

### Verification

- `npm run build` completed successfully after the Profile, Backup, System Center, and Profile Builder UI integration.
- `cargo check --message-format=short` completed successfully after the backend integration.
- The unused parameter in `install_modrinth_modpack` was removed; the latest `cargo check` completed without compiler warnings.

### Work in progress / known limitations

- Full end-to-end regression testing of Download Center and Modrinth update workflows remains pending before release.
- Update tracking is intended for mods installed through NOVA after tracking is enabled. Manually installed mods and older installs are not automatically discovered by the patch.
- The first Download Center implementation records task states and results; it does not provide byte-level progress, cancellation, or background transfers.
- The update workflow covers tracked Modrinth mod JARs, not every content category in the catalogue.
- The application metadata is set to `1.0.0`, but the release has not yet been published.

---

## [0.10.0]

- Modrinth is the single supported catalogue provider in the launcher UI.
- Added/maintained profile content management for mods, shaders, resource packs, datapacks, modpacks, and local ZIP world imports.
- Added staged background and wallpaper settings.
- Continued integration with the existing Prism Launcher profile library.
